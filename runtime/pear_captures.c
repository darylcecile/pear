/* Capture search is separate so Boolean tests never copy group offsets. */
enum { RX_SLOTS = 2 * (RX_GROUPS + 1), RX_OUTPUT_BYTES = 8 * 1024 * 1024 };
typedef struct {
    uint16_t id;
    size_t slots[RX_SLOTS];
} RxThread;

static void rx_thread(RxThread *t, uint16_t id, const size_t *slots, size_t bytes) {
    t->id = id;
    memcpy(t->slots, slots, bytes);
}

/* The first path to a state at this position wins. Visit alternatives in
   priority order. An accept discards lower priorities, but earlier threads
   may still extend a greedy match. There is no search backtracking. */
static int rx_capture_search(PearContext *c, const Regex *r, const unsigned char *s,
                             size_t size, size_t *result) {
    size_t capacity = r->count + 1, bytes = 2 * (r->groups + 1) * sizeof(size_t);
    RxThread *work = allocate(c, 3 * capacity, sizeof(RxThread));
    if (!work) return 0;
    RxThread *current = work, *next = current + capacity, *stack = next + capacity;
    size_t seen[RX_STATES + 1] = {0};
    size_t pos = 0, count = 0;
    unsigned steps = 0;
    int matched = 0;
    for (;;) {
        if ((++steps & 4095u) == 0 && pear_cancelled(c)) { pear_fail(c, "task cancelled"); break; }
        if (!matched) {
            if (!count && r->prefix_size && !rx_seek(c, r, s, size, &pos, RX_SIMD)) break;
            RxThread *start = &current[count++];
            start->id = r->start;
            memset(start->slots, 0xff, bytes);
            start->slots[0] = pos;
        }
        size_t end = pos, following = 0;
        uint32_t ch = pos < size ? rx_scalar(s, size, &end) : 0;
        for (size_t i = 0; i < count; ++i) {
            RxThread *thread = &current[i];
            uint16_t id = thread->id;
            size_t pending = 0;
            for (;;) {
                if (!id) {
                    memcpy(result, thread->slots, bytes);
                    result[1] = pos;
                    matched = 1;
                    goto advance;
                }
                if (seen[id] != pos + 1) {
                    seen[id] = pos + 1;
                    const RxState *state = &r->states[id];
                    if (state->lo == RX_SPLIT) {
                        rx_thread(&stack[pending++], state->next, thread->slots, bytes);
                        id = state->alt;
                        continue;
                    }
                    if (state->lo == RX_SAVE) {
                        thread->slots[state->hi] = pos;
                        id = state->next;
                        continue;
                    }
                    if (state->lo >= RX_BEGIN) {
                        if (rx_assertion(r, state, s, size, pos)) { id = state->next; continue; }
                    } else if (pos < size && rx_consumes(state, ch)) {
                        rx_thread(&next[following++], state->next, thread->slots, bytes);
                    }
                }
                if (!pending) break;
                /* Restore the branch into the current thread, not a stack
                   entry that the next split would overwrite. */
                RxThread *branch = &stack[--pending];
                id = branch->id;
                memcpy(thread->slots, branch->slots, bytes);
            }
        }
advance:
        if (pos == size || (!following && (matched || r->states[r->start].lo == RX_BEGIN))) break;
        pos = end;
        count = following;
        RxThread *swap = current; current = next; next = swap;
    }
    free(work);
    return matched;
}

/* Pear has already checked UTF-8. Count leading bytes only up to the last
   selected endpoint. ASCII byte offsets already are scalar offsets. */
static int rx_indices(PearContext *c, const PearValue *text, const size_t *slots, size_t *indices, size_t n) {
    if (text->as.text.size == text->as.text.count) {
        for (size_t i = 0; i < n; ++i) indices[i] = slots[i] == SIZE_MAX ? 0 : slots[i];
        return 1;
    }
    const unsigned char *s = (const unsigned char *)text->as.text.bytes;
    size_t pos = 0, scalar = 0;
    for (;;) {
        size_t next = SIZE_MAX;
        for (size_t i = 0; i < n; ++i) {
            if (slots[i] == pos) indices[i] = scalar;
            if (slots[i] > pos && slots[i] < next) next = slots[i];
        }
        if (next == SIZE_MAX) return 1;
        while (pos < next) {
            if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return 0; }
            size_t stop = next - pos > 65536 ? pos + 65536 : next;
            unsigned length = 0;
            for (; pos < stop; ++pos) length += (s[pos] & 0xc0) != 0x80;
            scalar += length;
        }
    }
}

static PearValue *regex_captures(PearContext *c, size_t count, PearValue *const *args) {
    if (!arity(c, count, 2) || !require(c, args[1], PEAR_STRING)) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_REGEX);
    if (!resource) return NULL;
    const Regex *r = resource->regex;
    if (r->groups > RX_GROUPS)
        return primitive_result(c, 0, error_value(c, "std.regex.RegexError", "more than 16 capture groups"));
    const unsigned char *s = (const unsigned char *)args[1]->as.text.bytes;
    size_t slots[RX_SLOTS], indices[RX_SLOTS] = {0};
    if (!rx_capture_search(c, r, s, args[1]->as.text.size, slots)) {
        if (pear_context_failed(c)) return NULL;
        return primitive_result(c, 1, pear_sequence_owned(c, PEAR_LIST, 0, NULL));
    }
    size_t n = r->groups + 1, remaining = RX_OUTPUT_BYTES;
    for (size_t i = 0; i < 2 * n; i += 2) {
        size_t length = slots[i + 1] - slots[i];
        if (length > remaining)
            return primitive_result(c, 0, error_value(c, "std.regex.RegexError", "capture text exceeds 8 MiB"));
        remaining -= length;
    }
    if (!rx_indices(c, args[1], slots, indices, 2 * n)) return NULL;
    const char *names[] = {"matched", "text", "begin", "end"};
    PearValue *items[RX_GROUPS + 1];
    for (size_t i = 0; i < n; ++i) {
        size_t k = 2 * i;
        int matched = slots[k] != SIZE_MAX;
        const char *text = matched ? (const char *)s + slots[k] : "";
        PearValue *fields[] = {pear_bool(matched), pear_string(text, slots[k + 1] - slots[k]),
                               pear_nat(indices[k]), pear_nat(indices[k + 1])};
        if (!fields[0] || !fields[1] || !fields[2] || !fields[3]) {
            for (size_t j = 0; j < 4; ++j) pear_drop(c, fields[j]);
            pear_fail(c, "out of memory");
            items[i] = NULL;
        } else {
            items[i] = pear_object_owned(c, "std.regex.Capture", 4, names, fields, NULL);
        }
        if (!items[i]) {
            for (size_t j = 0; j < i; ++j) pear_drop(c, items[j]);
            return NULL;
        }
    }
    return primitive_result(c, 1, pear_sequence_owned(c, PEAR_LIST, n, items));
}
