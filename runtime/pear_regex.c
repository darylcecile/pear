/* Private part of pear_runtime.c. Thompson NFA: no recursion during search,
   and no unbounded expansion of user patterns during compilation. */
#include "pear_unicode.c"
#if defined(__SSE2__) && !defined(PEAR_REGEX_SCALAR)
#include <emmintrin.h>
#define RX_SIMD 1
#define RX_SCANNER "SSE2"
#elif defined(__AARCH64EL__) && defined(__ARM_NEON) && !defined(PEAR_REGEX_SCALAR)
#include <arm_neon.h>
#define RX_SIMD 1
#define RX_SCANNER "NEON"
#else
#define RX_SIMD 0
#define RX_SCANNER "scalar"
#endif

enum { RX_BYTES = 4096, RX_STATES = 512, RX_DEPTH = 32, RX_GROUPS = 16, RX_LOOK_WIDTH = 16 };
enum { RX_ICASE = 1, RX_MULTILINE = 2, RX_DOTALL = 4, RX_BEHIND = 8, RX_NEGATIVE = 16 };
/* Values above the Unicode scalar range distinguish operators from literals. */
enum {
    RX_ANY = 0x110000, RX_DIGIT, RX_NO_DIGIT, RX_WORD, RX_NO_WORD, RX_SPACE, RX_NO_SPACE,
    RX_PROPERTY, RX_NO_PROPERTY, RX_CLASS, RX_NO_CLASS,
    RX_BEGIN, RX_END, RX_LINE_BEGIN, RX_LINE_END, RX_BOUNDARY, RX_NO_BOUNDARY,
    RX_LOOK, RX_EMPTY, RX_SAVE, RX_SPLIT
};
typedef struct {
    uint32_t lo;
    union { uint32_t hi; uint16_t test_alt; };
    uint16_t next, alt, test_next;
    unsigned char flags;
} RxState;
typedef struct Regex {
    uint16_t start, count, prefix_size, groups;
    int literal;
    unsigned char prefix[RX_STATES];
    RxState states[]; /* State zero accepts. Class ranges follow their class. */
} Regex;
typedef struct {
    Regex *program;
    const unsigned char *pattern;
    size_t size, pos, capacity;
    const char *error;
    unsigned char flags;
} RxParser;

/* Pear Strings have already passed utf8_count. All callers are at a scalar
   boundary: ASCII prefix matches cannot start at a continuation byte. */
static uint32_t rx_scalar(const unsigned char *s, size_t size, size_t *pos) {
    unsigned first = s[*pos];
    if (first < 128) { ++*pos; return first; }
    size_t width = utf8_width(s + *pos, size - *pos);
    uint32_t value = first & (0x7fu >> width);
    for (size_t i = 1; i < width; ++i) value = (value << 6) | (s[*pos + i] & 63u);
    *pos += width;
    return value;
}

static int rx_peek(const RxParser *p) {
    return p->pos < p->size ? p->pattern[p->pos] : -1;
}
static int rx_take(RxParser *p, int ch) {
    if (rx_peek(p) != ch) return 0;
    ++p->pos;
    return 1;
}
static uint32_t rx_character(RxParser *p, uint32_t *property) {
    if (!rx_take(p, '\\')) return rx_scalar(p->pattern, p->size, &p->pos);
    int escape = rx_peek(p);
    if (escape < 0) { p->error = "incomplete escape"; return 0; }
    ++p->pos;
    switch (escape) {
        case 'n': return '\n';
        case 'r': return '\r';
        case 't': return '\t';
        case 'd': return RX_DIGIT;
        case 'D': return RX_NO_DIGIT;
        case 'w': return RX_WORD;
        case 'W': return RX_NO_WORD;
        case 's': return RX_SPACE;
        case 'S': return RX_NO_SPACE;
        case 'b': return RX_BOUNDARY;
        case 'B': return RX_NO_BOUNDARY;
        case 'p': case 'P': {
            if (!rx_take(p, '{')) { p->error = "expected property name"; return 0; }
            size_t start = p->pos;
            while (p->pos < p->size && rx_peek(p) != '}') ++p->pos;
            *property = rx_property(p->pattern + start, p->pos - start);
            if (!rx_take(p, '}') || !*property) p->error = "invalid Unicode property";
            return escape == 'p' ? RX_PROPERTY : RX_NO_PROPERTY;
        }
        default:
            if (escape && strchr("\\.^$|()[]{}*+?-", escape)) return (unsigned)escape;
            p->error = "unsupported escape";
            return 0;
    }
}
static uint16_t rx_emit(RxParser *p, uint32_t lo, uint32_t hi) {
    if (p->program->count >= p->capacity) { p->error = "too many regex states"; return 0; }
    uint16_t id = ++p->program->count;
    p->program->states[id] = (RxState){.lo = lo, .hi = hi, .flags = p->flags};
    return id;
}
static uint16_t rx_class(RxParser *p) {
    uint16_t id = rx_emit(p, rx_take(p, '^') ? RX_NO_CLASS : RX_CLASS, 0);
    if (!id) return 0;
    while (p->pos < p->size && rx_peek(p) != ']') {
        if (rx_peek(p) == '[') { p->error = "nested class"; return 0; }
        uint32_t property = 0;
        uint32_t lo = rx_character(p, &property), hi = lo;
        if (p->error) return 0;
        if (lo >= RX_BEGIN) { p->error = "assertion in class"; return 0; }
        if (rx_peek(p) == '-' && p->pos + 1 < p->size && p->pattern[p->pos + 1] != ']') {
            ++p->pos;
            hi = rx_character(p, &property);
            if (p->error || lo > hi || hi >= RX_ANY) { p->error = "invalid class range"; return 0; }
        }
        if (!rx_emit(p, lo, property ? property : hi)) return 0;
    }
    if (!rx_take(p, ']') || p->program->count == id) { p->error = "invalid class"; return 0; }
    p->program->states[id].hi = p->program->count - id;
    return id;
}

static uint16_t rx_token(RxParser *p) {
    int ch = rx_peek(p);
    if (ch > 0 && strchr("()|*+?{}]", ch)) { p->error = "unexpected metacharacter"; return 0; }
    if (rx_take(p, '[')) return rx_class(p);
    uint32_t token, property = 0;
    if (rx_take(p, '.')) token = RX_ANY;
    else if (rx_take(p, '^')) token = (p->flags & RX_MULTILINE) ? RX_LINE_BEGIN : RX_BEGIN;
    else if (rx_take(p, '$')) token = (p->flags & RX_MULTILINE) ? RX_LINE_END : RX_END;
    else token = rx_character(p, &property);
    return p->error ? 0 : rx_emit(p, token, property ? property : token);
}

/* Lookaround bodies are adjacent consuming states, not subprograms. Each
   test examines a bounded window and never starts another search. */
static uint16_t rx_look(RxParser *p) {
    int behind = rx_take(p, '<');
    int negative = rx_take(p, '!');
    if (!negative && !rx_take(p, '=')) { p->error = "unsupported group"; return 0; }
    uint16_t id = rx_emit(p, RX_LOOK, 0);
    if (!id) return 0;
    RxState *look = &p->program->states[id];
    look->alt = id + 1;
    if (behind) look->flags |= RX_BEHIND;
    if (negative) look->flags |= RX_NEGATIVE;
    while (p->pos < p->size && rx_peek(p) != ')') {
        if (look->hi == RX_LOOK_WIDTH) { p->error = "lookaround width limit"; return 0; }
        uint16_t token = rx_token(p);
        if (!token) return 0;
        if (p->program->states[token].lo >= RX_BEGIN) { p->error = "assertion in lookaround"; return 0; }
        ++look->hi;
    }
    if (!look->hi || !rx_take(p, ')')) { p->error = "invalid lookaround"; return 0; }
    return id;
}

static int rx_flags(RxParser *p) {
    unsigned enabled = 0, disabled = 0;
    int remove = 0;
    while (p->pos < p->size) {
        int ch = rx_peek(p);
        if (!remove && rx_take(p, '-')) { remove = 1; continue; }
        unsigned bit = ch == 'i' ? RX_ICASE : ch == 'm' ? RX_MULTILINE : ch == 's' ? RX_DOTALL : 0;
        if (!bit || ((enabled | disabled) & bit)) break;
        if (remove) disabled |= bit;
        else enabled |= bit;
        ++p->pos;
    }
    if ((!enabled && !disabled) || (remove && !disabled) || (rx_peek(p) != ':' && rx_peek(p) != ')')) {
        p->error = "invalid inline flags";
        return 0;
    }
    p->flags = (unsigned char)((p->flags | enabled) & ~disabled);
    return 1;
}

/* Unresolved exits form a linked list through next. Joining two alternatives
   is constant time. Concatenation patches each exit exactly once. */
typedef struct { uint16_t start, head, tail; int nullable; } RxFragment;
static void rx_patch(Regex *r, RxFragment a, uint16_t target) {
    for (uint16_t id = a.head; id;) {
        uint16_t next = r->states[id].next;
        r->states[id].next = target;
        id = next;
    }
}
static RxFragment rx_expression(RxParser *p, unsigned depth);
static RxFragment rx_single(uint16_t id) {
    return (RxFragment){id, id, id, 0};
}
static RxFragment rx_concat(Regex *r, RxFragment left, RxFragment right) {
    if (!left.start) return right;
    rx_patch(r, left, right.start);
    return (RxFragment){left.start, right.head, right.tail, left.nullable && right.nullable};
}
static RxFragment rx_group(RxParser *p, unsigned depth, int *assertion) {
    if (depth == RX_DEPTH) { p->error = "regex nesting limit"; return rx_single(0); }
    Regex *r = p->program;
    unsigned char outer = p->flags;
    uint16_t opening = 0;
    if (!rx_take(p, '?')) {
        opening = rx_emit(p, RX_SAVE, 2u * ++r->groups);
        if (!opening) return rx_single(0);
    } else if (!rx_take(p, ':')) {
        if (rx_peek(p) == '=' || rx_peek(p) == '!' || rx_peek(p) == '<') {
            *assertion = 1;
            return rx_single(rx_look(p));
        }
        if (!rx_flags(p)) return rx_single(0);
        if (rx_take(p, ')')) {
            *assertion = 1;
            return rx_single(rx_emit(p, RX_EMPTY, 0));
        }
        ++p->pos; /* The validated flag list ends in ':'. */
    }
    RxFragment body = rx_expression(p, depth + 1);
    p->flags = outer;
    if (p->error) return body;
    if (!rx_take(p, ')')) { p->error = "unclosed group"; return body; }
    if (!opening) return body;
    uint16_t closing = rx_emit(p, RX_SAVE, r->states[opening].hi + 1);
    if (!closing) return body;
    r->states[opening].next = body.start;
    rx_patch(r, body, closing);
    return (RxFragment){opening, closing, closing, body.nullable};
}
static RxFragment rx_repeat(RxParser *p, RxFragment atom, int repeat) {
    uint16_t split = rx_emit(p, RX_SPLIT, 0);
    if (!split) return atom;
    Regex *r = p->program;
    r->states[split].alt = atom.start;
    if (repeat == '?') {
        r->states[atom.tail].next = split;
        return (RxFragment){split, atom.head, split, 1};
    }
    rx_patch(r, atom, split);
    if (repeat == '*' && atom.nullable) {
        /* Give the first empty iteration priority over skipping the group.
           A separate entry for (x+)? keeps the loop itself deduplicated. */
        uint16_t entry = rx_emit(p, RX_SPLIT, 0);
        if (!entry) return atom;
        r->states[entry].alt = atom.start;
        r->states[split].next = entry;
        return (RxFragment){entry, split, entry, 1};
    }
    return (RxFragment){repeat == '+' ? atom.start : split, split, split, repeat == '*' || atom.nullable};
}
static unsigned rx_count(RxParser *p) {
    unsigned count = 0;
    if (rx_peek(p) < '0' || rx_peek(p) > '9') p->error = "expected repetition count";
    while (rx_peek(p) >= '0' && rx_peek(p) <= '9') {
        unsigned digit = p->pattern[p->pos++] - '0';
        if (count > (RX_STATES - digit) / 10) { p->error = "repetition count limit"; return 0; }
        count = 10 * count + digit;
    }
    return count;
}
static RxFragment rx_counted(RxParser *p, RxFragment atom, unsigned before) {
    unsigned min = rx_count(p), max = min;
    int unbounded = 0;
    if (!p->error && rx_take(p, ',')) {
        if (rx_peek(p) == '}') unbounded = 1;
        else max = rx_count(p);
    }
    if (p->error) return atom;
    if (!rx_take(p, '}') || min > max) { p->error = "invalid repetition bounds"; return atom; }
    Regex *r = p->program;
    if (!max) {
        if (unbounded) return rx_repeat(p, atom, '*');
        r->count = (uint16_t)before;
        RxFragment empty = rx_single(rx_emit(p, RX_EMPTY, 0));
        empty.nullable = 1;
        return empty;
    }
    unsigned width = r->count - before;
    unsigned splits = unbounded ? 1 : max - min;
    size_t remaining = p->capacity - before;
    if (splits > remaining || max > (remaining - splits) / width) {
        p->error = "too many regex states";
        return atom;
    }
    /* Copy before patching any exits. Only links are relative to the
       fragment; capture slot numbers and inline class data stay intact. */
    for (unsigned copy = 1; copy < max; ++copy) {
        unsigned offset = copy * width;
        for (unsigned i = before + 1; i <= before + width; ++i) {
            RxState state = r->states[i];
            if (state.next) state.next += offset;
            if (state.alt) state.alt += offset;
            r->states[++r->count] = state;
        }
    }
    RxFragment sequence = {0};
    for (unsigned i = 0; i < max; ++i) {
        uint16_t offset = (uint16_t)(i * width);
        RxFragment part = {atom.start + offset, atom.head + offset, atom.tail + offset, atom.nullable};
        if (unbounded && i + 1 == max) part = rx_repeat(p, part, '+');
        else if (i >= min) part = rx_repeat(p, part, '?');
        sequence = rx_concat(r, sequence, part);
    }
    return sequence;
}
static RxFragment rx_atom(RxParser *p, unsigned depth) {
    unsigned before = p->program->count;
    int assertion = 0;
    RxFragment atom;
    if (rx_take(p, '(')) atom = rx_group(p, depth, &assertion);
    else {
        atom = rx_single(rx_token(p));
        if (atom.start) assertion = p->program->states[atom.start].lo >= RX_BEGIN;
    }
    if (assertion) atom.nullable = 1;
    int repeat = rx_peek(p);
    if (p->error || (repeat != '*' && repeat != '+' && repeat != '?' && repeat != '{')) return atom;
    if (assertion) { p->error = "repeated assertion"; return atom; }
    ++p->pos;
    return repeat == '{' ? rx_counted(p, atom, before) : rx_repeat(p, atom, repeat);
}
static RxFragment rx_expression(RxParser *p, unsigned depth) {
    RxFragment result = {0};
    Regex *r = p->program;
    do {
        RxFragment sequence = {0};
        while (p->pos < p->size && rx_peek(p) != ')' && rx_peek(p) != '|') {
            RxFragment atom = rx_atom(p, depth);
            if (p->error) return result;
            sequence = rx_concat(r, sequence, atom);
        }
        if (!sequence.start) { p->error = "empty group or alternative"; return result; }
        if (!result.start) result = sequence;
        else {
            uint16_t split = rx_emit(p, RX_SPLIT, 0);
            if (!split) return result;
            r->states[split].alt = result.start;
            r->states[split].next = sequence.start;
            r->states[result.tail].next = sequence.head;
            result = (RxFragment){split, result.head, sequence.tail, result.nullable || sequence.nullable};
        }
    } while (rx_take(p, '|'));
    return result;
}

/* Boolean searches can jump over capture markers. Only a split can form
   a cycle, so a chain of these zero-width markers always terminates. */
static uint16_t rx_without_tags(const Regex *r, uint16_t id) {
    while (r->states[id].lo == RX_SAVE || r->states[id].lo == RX_EMPTY)
        id = r->states[id].next;
    return id;
}
static PearValue *regex_compile(PearContext *c, size_t count, PearValue *const *args) {
    if (!arity(c, count, 1) || !require(c, args[0], PEAR_STRING)) return NULL;
    size_t size = args[0]->as.text.size;
    const char *type = "std.regex.RegexError";
    if (size > RX_BYTES) return primitive_result(c, 0, error_value(c, type, "regex byte limit"));
    const unsigned char *pattern = (const unsigned char *)args[0]->as.text.bytes;
    /* Counted repetitions can fill the budget. A nullable star needs one
       extra split. Other tokens emit at most one state per source byte. */
    size_t capacity = size;
    for (size_t i = 0; i < size && capacity < RX_STATES; ++i) {
        if (pattern[i] == '{') capacity = RX_STATES;
        else if (pattern[i] == '*') ++capacity;
    }
    if (capacity > RX_STATES) capacity = RX_STATES;
    Regex *r = allocate(c, 1, sizeof(*r) + (capacity + 1) * sizeof(RxState));
    if (!r) return NULL;
    RxParser p = {.program = r, .pattern = pattern, .size = size, .capacity = capacity};
    if (size) {
        RxFragment root = rx_expression(&p, 0);
        if (p.error || p.pos != size) {
            free(r);
            return primitive_result(c, 0, error_value(c, type, p.error ? p.error : "unmatched closing group"));
        }
        rx_patch(r, root, 0);
        r->start = root.start;
    }
    for (uint16_t i = 1; i <= r->count; ++i) {
        RxState *state = &r->states[i];
        if (state->lo == RX_SAVE || state->lo == RX_EMPTY) continue;
        state->test_next = rx_without_tags(r, state->next);
        if (state->lo == RX_SPLIT) state->test_alt = rx_without_tags(r, state->alt);
    }
    uint16_t id = rx_without_tags(r, r->start);
    while (id && r->states[id].lo < 128 && !(r->states[id].flags & RX_ICASE)) {
        r->prefix[r->prefix_size++] = (unsigned char)r->states[id].lo;
        id = r->states[id].test_next;
    }
    r->literal = !id;
    PearValue *owner = resource_value(c, RESOURCE_REGEX);
    if (!owner) { free(r); return NULL; }
    owner->as.resource->regex = r;
    return primitive_result(c, 1, owner);
}

/* The caller supplies the number of possible starts, not the byte count.
   Thus both unaligned loads, including the one at the last byte, fit. */
static size_t rx_prefix(const Regex *r, const unsigned char *s, size_t starts, int simd) {
    const unsigned char *prefix = r->prefix;
    size_t last = r->prefix_size - 1, i = 0;
#if RX_SIMD
    if (simd) {
        unsigned char first_byte = prefix[0], last_byte = prefix[last];
        for (; starts - i >= 16; i += 16) {
#if defined(__SSE2__)
            __m128i a = _mm_loadu_si128((const __m128i *)(s + i));
            __m128i b = _mm_loadu_si128((const __m128i *)(s + i + last));
            __m128i hit = _mm_and_si128(_mm_cmpeq_epi8(a, _mm_set1_epi8((char)first_byte)),
                                        _mm_cmpeq_epi8(b, _mm_set1_epi8((char)last_byte)));
            unsigned mask = (unsigned)_mm_movemask_epi8(hit);
            enum { bits_per_lane = 1 };
#else
            uint8x16_t a = vceqq_u8(vld1q_u8(s + i), vdupq_n_u8(first_byte));
            uint8x16_t b = vceqq_u8(vld1q_u8(s + i + last), vdupq_n_u8(last_byte));
            /* Narrow each pair of comparison bytes to two nibbles, then
               keep one bit per lane so each candidate is visited once. */
            uint8x8_t packed = vshrn_n_u16(vreinterpretq_u16_u8(vandq_u8(a, b)), 4);
            uint64_t mask = vget_lane_u64(vreinterpret_u64_u8(packed), 0) & UINT64_C(0x1111111111111111);
            enum { bits_per_lane = 4 };
#endif
            while (mask) {
                size_t at = i + (unsigned)__builtin_ctzll(mask) / bits_per_lane;
                if (last < 2 || !memcmp(s + at, prefix, last + 1)) return at;
                mask &= mask - 1;
            }
        }
    }
#else
    (void)simd;
#endif
    for (; i < starts; ++i)
        if (s[i] == prefix[0] && s[i + last] == prefix[last] &&
            (last < 2 || !memcmp(s + i, prefix, last + 1))) break;
    return i;
}
static int rx_seek(PearContext *c, const Regex *r, const unsigned char *s, size_t size,
                   size_t *pos, int simd) {
    while (size - *pos >= r->prefix_size) {
        size_t starts = size - *pos - r->prefix_size + 1;
        if (starts > 65536) starts = 65536;
        size_t skip = rx_prefix(r, s + *pos, starts, simd);
        *pos += skip;
        if (skip < starts) return 1;
        if (pear_cancelled(c)) { pear_fail(c, "task cancelled"); return 0; }
    }
    return 0;
}
static int rx_letter(uint32_t ch) {
    return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z');
}
static int rx_word(uint32_t ch) {
    return rx_letter(ch) || (ch >= '0' && ch <= '9') || ch == '_';
}
static int rx_range(const RxState *state, uint32_t ch) {
    if (state->lo < RX_ANY) {
        if (state->lo <= ch && ch <= state->hi) return 1;
        if (!(state->flags & RX_ICASE) || !rx_letter(ch)) return 0;
        ch ^= 32u;
        return state->lo <= ch && ch <= state->hi;
    }
    if (state->lo == RX_ANY) return (state->flags & RX_DOTALL) || ch != '\n';
    if (state->lo == RX_PROPERTY || state->lo == RX_NO_PROPERTY)
        return rx_property_matches(state->hi, ch) != (state->lo == RX_NO_PROPERTY);
    int digit = ch >= '0' && ch <= '9';
    if (state->lo <= RX_NO_DIGIT) return digit != (state->lo == RX_NO_DIGIT);
    if (state->lo <= RX_NO_WORD) return rx_word(ch) != (state->lo == RX_NO_WORD);
    return (ch == ' ' || (ch >= '\t' && ch <= '\r')) != (state->lo == RX_NO_SPACE);
}
static int rx_consumes(const RxState *state, uint32_t ch) {
    if (state->lo < RX_CLASS) return rx_range(state, ch);
    for (uint32_t i = 1; i <= state->hi; ++i)
        if (rx_range(state + i, ch)) return state->lo == RX_CLASS;
    return state->lo == RX_NO_CLASS;
}

static int rx_assertion(const Regex *r, const RxState *state, const unsigned char *s, size_t size, size_t pos) {
    switch (state->lo) {
        case RX_BEGIN: return !pos;
        case RX_END: return pos == size;
        case RX_LINE_BEGIN: return !pos || s[pos - 1] == '\n';
        case RX_LINE_END: return pos == size || s[pos] == '\n';
        case RX_BOUNDARY: case RX_NO_BOUNDARY: {
            int left = pos && rx_word(s[pos - 1]);
            int right = pos < size && rx_word(s[pos]);
            return (left != right) == (state->lo == RX_BOUNDARY);
        }
        case RX_LOOK: {
            int negative = (state->flags & RX_NEGATIVE) != 0;
            if (state->flags & RX_BEHIND) {
                for (uint32_t i = 0; i < state->hi; ++i) {
                    if (!pos) return negative;
                    --pos;
                    while (pos && (s[pos] & 0xc0) == 0x80) --pos;
                }
            }
            const RxState *token = r->states + state->alt;
            for (uint32_t i = 0; i < state->hi; ++i) {
                if (pos == size || !rx_consumes(token, rx_scalar(s, size, &pos))) return negative;
                if (token->lo == RX_CLASS || token->lo == RX_NO_CLASS) token += token->hi;
                ++token;
            }
            return !negative;
        }
        case RX_EMPTY: return 1;
        default: return 0;
    }
}

/* A sparse set doubles as the work queue for zero-width transitions. A
   state occurs at most once per position, even in cycles like (a?)*. */
typedef struct {
    uint16_t count, ids[RX_STATES + 1], index[RX_STATES + 1];
} RxSet;
static void rx_add(RxSet *set, uint16_t id) {
    uint16_t index = set->index[id];
    if (index < set->count && set->ids[index] == id) return;
    set->index[id] = set->count;
    set->ids[set->count++] = id;
}
static int rx_search(PearContext *c, const Regex *r, const unsigned char *s, size_t size, int simd) {
    uint16_t start = rx_without_tags(r, r->start);
    if (!start) return 1;
    int anchored = r->states[start].lo == RX_BEGIN;
    RxSet a = {0}, b = {0}, *current = &a, *next = &b;
    size_t pos = 0;
    unsigned steps = 0;
    for (;;) {
        if ((++steps & 4095u) == 0 && pear_cancelled(c)) { pear_fail(c, "task cancelled"); return 0; }
        if (!current->count && r->prefix_size) {
            if (!rx_seek(c, r, s, size, &pos, simd)) return 0;
            if (r->literal) return 1;
        }
        if (!anchored || !pos) rx_add(current, start);
        size_t end = pos;
        uint32_t ch = pos < size ? rx_scalar(s, size, &end) : 0;
        for (uint16_t i = 0; i < current->count; ++i) {
            uint16_t id = current->ids[i];
            if (!id) return 1;
            const RxState *state = &r->states[id];
            if (state->lo < RX_BEGIN) {
                if (pos < size && (state->lo == ch ||
                    ((state->lo >= RX_ANY || (state->flags & RX_ICASE)) && rx_consumes(state, ch))))
                    rx_add(next, state->test_next);
            } else if (state->lo == RX_SPLIT) {
                rx_add(current, state->test_alt);
                rx_add(current, state->test_next);
            } else if (rx_assertion(r, state, s, size, pos)) {
                rx_add(current, state->test_next);
            }
        }
        if (pos == size || (!next->count && anchored)) return 0;
        pos = end;
        current->count = 0;
        RxSet *swap = current; current = next; next = swap;
    }
}
static PearValue *regex_is_match(PearContext *c, size_t count, PearValue *const *args) {
    if (!arity(c, count, 2) || !require(c, args[1], PEAR_STRING)) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_REGEX);
    if (!resource) return NULL;
    const unsigned char *s = (const unsigned char *)args[1]->as.text.bytes;
    int found = rx_search(c, resource->regex, s, args[1]->as.text.size, RX_SIMD);
    return primitive_value(c, pear_bool(found));
}
