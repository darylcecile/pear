/* Included by pear_runtime.c. Secrets, environment, builders, JSON values and file streams. */
#define STD_MAX_CHUNK (16u * 1024 * 1024)
enum { JSON_MAX_DEPTH = 128 };

typedef struct Buffer { char *bytes; size_t size, capacity; } Buffer;
typedef struct Builder { Text *storage; size_t size, capacity; } Builder;
typedef struct Secret { size_t size, label_size; char text[]; } Secret;
typedef struct StdoutWriter {
    char *bytes;
    size_t size, capacity;
    int finished, failed;
} StdoutWriter;

static int buffer_append(PearContext *c, Buffer *b, const char *data, size_t n) {
    if (n > b->capacity - b->size) {
        if (n > SIZE_MAX / 2 - b->size) { pear_fail(c, "buffer too large"); return 0; }
        size_t capacity = b->capacity ? b->capacity : 64;
        while (capacity < b->size + n) capacity *= 2;
        char *bytes = realloc(b->bytes, capacity);
        if (!bytes) { pear_fail(c, "out of memory"); return 0; }
        b->bytes = bytes; b->capacity = capacity;
    }
    if (n) memcpy(b->bytes + b->size, data, n);
    b->size += n;
    return 1;
}
/* Validates bytes from outside Pear. Allocation failure stays distinct from bad input. */
static PearValue *text_result(PearContext *c, const char *data, size_t n, const char *type, const char *message) {
    PearValue *text = pear_string(data, n);
    size_t scalars;
    if (!text && !utf8_count(data, n, &scalars)) return error_result(c, type, message);
    return primitive_result(c, 1, text);
}

static int unicode_scalar(uint64_t code) { return code <= 0x10ffff && (code < 0xd800 || code > 0xdfff); }
/* Pear strings are always valid UTF-8, so only the width needs checking. */
static uint64_t utf8_decode(const unsigned char *text, size_t width) {
    uint64_t code = width == 1 ? text[0] : text[0] & (0x7fu >> width);
    for (size_t i = 1; i < width; ++i) code = (code << 6) | (text[i] & 63);
    return code;
}
static PearValue *codepoints_encode(PearContext *c, const PearValue *list) {
    if (!require(c, list, PEAR_LIST)) return NULL;
    size_t count = list->as.sequence.count, size = 0;
    for (size_t i = 0; i < count; ++i) {
        uint64_t code = pear_as_nat(c, list->as.sequence.items[i]);
        if (pear_context_failed(c)) return NULL;
        if (!unicode_scalar(code)) return error_result(c, "std.data.DataError", "expected Unicode scalar values");
        size += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    }
    PearValue *text = primitive_value(c, text_new(PEAR_STRING, size, count));
    if (!text) return NULL;
    size_t at = 0;
    for (size_t i = 0; i < count; ++i)
        at += utf8_encode(text->as.text.bytes + at, (unsigned)pear_as_nat(c, list->as.sequence.items[i]));
    return primitive_result(c, 1, text);
}
static PearValue *codepoints_decode(PearContext *c, const PearValue *text) {
    PearValue *list = pear_sequence(c, PEAR_LIST, 0, NULL);
    if (!list) return NULL;
    if (!reserve(c, list, text->as.text.count)) { pear_drop(c, list); return NULL; }
    const unsigned char *bytes = (const unsigned char *)text->as.text.bytes;
    for (size_t at = 0, width; at < text->as.text.size; at += width) {
        width = utf8_width(bytes + at, text->as.text.size - at);
        PearValue *code = primitive_value(c, pear_nat(utf8_decode(bytes + at, width)));
        if (!code || !append_owned(c, list, code)) { pear_drop(c, list); return NULL; }
    }
    return list;
}
static PearValue *bytes_from_list(PearContext *c, const PearValue *list) {
    if (!require(c, list, PEAR_LIST)) return NULL;
    size_t count = list->as.sequence.count;
    PearValue *bytes = primitive_value(c, text_new(PEAR_BYTES, count, count));
    if (!bytes) return NULL;
    for (size_t i = 0; i < count; ++i) {
        uint64_t byte = pear_as_nat(c, list->as.sequence.items[i]);
        if (byte > 255 || pear_context_failed(c)) {
            pear_drop(c, bytes);
            return pear_context_failed(c) ? NULL : error_result(c, "std.data.DataError", "expected bytes from 0 through 255");
        }
        bytes->as.text.bytes[i] = (char)byte;
    }
    return primitive_result(c, 1, bytes);
}
static PearValue *unicode_call(PearContext *c, const char *name, size_t count, PearValue *const *args) {
    const char *type = "std.data.DataError";
    int at = !strcmp(name, "String.codepoint_at");
    if (!arity(c, count, at ? 2 : 1)) return NULL;
    if (!strcmp(name, "Bytes.from_list")) return bytes_from_list(c, args[0]);
    if (!strcmp(name, "String.from_codepoints")) return codepoints_encode(c, args[0]);
    if (!strcmp(name, "String.from_codepoint")) {
        uint64_t code = pear_as_nat(c, args[0]);
        if (pear_context_failed(c)) return NULL;
        if (!unicode_scalar(code)) return error_result(c, type, "expected a Unicode scalar value");
        char text[4];
        return primitive_result(c, 1, pear_string(text, utf8_encode(text, (unsigned)code)));
    }
    if (!require(c, args[0], PEAR_STRING)) return NULL;
    if (!at) return codepoints_decode(c, args[0]);
    uint64_t index = pear_as_nat(c, args[1]);
    if (pear_context_failed(c)) return NULL;
    if (index >= args[0]->as.text.count) return error_result(c, type, "codepoint index is out of bounds");
    const unsigned char *bytes = (const unsigned char *)args[0]->as.text.bytes;
    size_t size = args[0]->as.text.size, offset = 0;
    if (size == args[0]->as.text.count) offset = (size_t)index;
    else while (index--) offset += utf8_width(bytes + offset, size - offset);
    return primitive_result(c, 1, pear_nat(utf8_decode(bytes + offset, utf8_width(bytes + offset, size - offset))));
}

/* The volatile store keeps the compiler from removing a wipe before free. */
static void secret_wipe(void *state) {
    Secret *secret = state;
    volatile char *text = secret->text;
    for (size_t i = 0; i < secret->size; ++i) text[i] = 0;
}
static int secret_equal(const Resource *a, const Resource *b) {
    const Secret *left = a->state, *right = b->state;
    if (left->size != right->size) return 0;
    volatile unsigned char difference = 0;
    for (size_t i = 0; i < left->size; ++i) difference |= (unsigned char)(left->text[i] ^ right->text[i]);
    return !difference;
}
static const char *secret_label(const Resource *resource, size_t *size) {
    const Secret *secret = resource->state;
    *size = secret->label_size;
    return secret->text + secret->size;
}
static PearValue *secret_new(PearContext *c, const char *text, size_t size, const char *label, size_t label_size) {
    if (size > SIZE_MAX - sizeof(Secret) || label_size > SIZE_MAX - sizeof(Secret) - size) {
        pear_fail(c, "allocation size overflow"); return NULL;
    }
    Secret *secret = allocate(c, 1, sizeof(*secret) + size + label_size);
    if (!secret) return NULL;
    secret->size = size; secret->label_size = label_size;
    if (size) memcpy(secret->text, text, size);
    memcpy(secret->text + size, label, label_size);
    PearValue *value = resource_value(c, RESOURCE_SECRET);
    if (!value) { secret_wipe(secret); free(secret); return NULL; }
    value->as.resource->state = secret;
    return value;
}
static PearValue *secret_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!arity(c, count, 1)) return NULL;
    if (!strcmp(op, "create")) {
        static const char label[] = "[redacted]";
        if (!require(c, args[0], PEAR_STRING)) return NULL;
        return secret_new(c, args[0]->as.text.bytes, args[0]->as.text.size, label, sizeof(label) - 1);
    }
    if (strcmp(op, "use")) { pear_fail(c, "unknown Secret operation"); return NULL; }
    Resource *resource = get_resource(c, args[0], RESOURCE_SECRET);
    if (!resource) return NULL;
    const Secret *secret = resource->state;
    return primitive_value(c, pear_string(secret->text, secret->size));
}

extern char **environ;
static int name_order(const void *left, const void *right) {
    return strcmp(*(const char *const *)left, *(const char *const *)right);
}
static PearValue *env_names(PearContext *c) {
    size_t count = 0;
    while (environ && environ[count]) ++count;
    char **names = allocate(c, count, sizeof(*names));
    if (!names) return NULL;
    size_t kept = 0;
    for (size_t i = 0; i < count; ++i) {
        const char *end = strchr(environ[i], '=');
        if (!end || end == environ[i]) continue;
        names[kept] = copy_string(environ[i], (size_t)(end - environ[i]));
        if (!names[kept]) { pear_fail(c, "out of memory"); break; }
        ++kept;
    }
    qsort(names, kept, sizeof(*names), name_order);
    PearValue *list = pear_sequence(c, PEAR_LIST, 0, NULL);
    for (size_t i = 0; list && i < kept && !pear_context_failed(c); ++i) {
        size_t size = strlen(names[i]), scalars;
        if ((i && !strcmp(names[i], names[i - 1])) || !utf8_count(names[i], size, &scalars)) continue;
        PearValue *name = primitive_value(c, pear_string(names[i], size));
        if (name) append_owned(c, list, name);
    }
    for (size_t i = 0; i < kept; ++i) free(names[i]);
    free(names);
    return primitive_value(c, list);
}
static PearValue *env_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.env.EnvError";
    if (!strcmp(op, "names")) return arity(c, count, 0) ? env_names(c) : NULL;
    if (strcmp(op, "get")) { pear_fail(c, "unknown environment operation"); return NULL; }
    if (!arity(c, count, 1) || !require(c, args[0], PEAR_STRING)) return NULL;
    const char *name = args[0]->as.text.bytes;
    size_t size = args[0]->as.text.size, scalars;
    if (!size || memchr(name, 0, size) || memchr(name, '=', size))
        return error_result(c, type, "expected a nonempty variable name without = or NUL");
    const char *value = getenv(name);
    Buffer text = {0};
    if (!value) {
        static const char suffix[] = " is not set";
        PearValue *result = NULL;
        if (buffer_append(c, &text, name, size) && buffer_append(c, &text, suffix, sizeof(suffix)))
            result = error_result(c, type, text.bytes);
        free(text.bytes); return result;
    }
    if (!utf8_count(value, strlen(value), &scalars))
        return error_result(c, type, "the variable's value is not valid UTF-8");
    PearValue *secret = NULL;
    if (buffer_append(c, &text, "[env.", 5) && buffer_append(c, &text, name, size) && buffer_append(c, &text, "]", 1))
        secret = secret_new(c, value, strlen(value), text.bytes, text.size);
    free(text.bytes);
    return primitive_result(c, 1, secret);
}

static PearValue *builder_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!strcmp(op, "create")) return pear_builder_op(c, PEAR_BUILDER_CREATE, count, args);
    if (!strcmp(op, "append")) return pear_builder_op(c, PEAR_BUILDER_APPEND, count, args);
    if (!strcmp(op, "append_bytes")) return pear_builder_op(c, PEAR_BUILDER_APPEND_BYTES, count, args);
    if (!strcmp(op, "to_text")) return pear_builder_op(c, PEAR_BUILDER_TO_TEXT, count, args);
    if (!strcmp(op, "to_bytes")) return pear_builder_op(c, PEAR_BUILDER_TO_BYTES, count, args);
    if (!strcmp(op, "drain_bytes")) return pear_builder_op(c, PEAR_BUILDER_DRAIN_BYTES, count, args);
    pear_fail(c, "unknown Builder operation"); return NULL;
}
static int builder_reserve(PearContext *c, Builder *buffer, size_t size) {
    if (buffer->size == SIZE_MAX || size > SIZE_MAX - buffer->size - 1) {
        pear_fail(c, "buffer too large");
        return 0;
    }
    size_t needed = buffer->size + size;
    if (needed <= buffer->capacity) return 1;
    size_t capacity = buffer->capacity ? buffer->capacity : 64;
    while (capacity < needed) {
        if (capacity > SIZE_MAX / 2) { capacity = needed; break; }
        capacity *= 2;
    }
    if (capacity > SIZE_MAX - sizeof(Text) - 1) { pear_fail(c, "buffer too large"); return 0; }
    Text *storage = malloc(sizeof(Text) + capacity + 1);
    if (!storage) { pear_fail(c, "out of memory"); return 0; }
    atomic_init(&storage->references, 1);
    atomic_init(&storage->characters, NULL);
    if (buffer->storage) {
        memcpy(storage->bytes, buffer->storage->bytes, buffer->size + 1);
        free(buffer->storage);
    } else storage->bytes[0] = 0;
    buffer->storage = storage;
    buffer->capacity = capacity;
    return 1;
}
static int builder_append(PearContext *c, Builder *buffer, const char *bytes, size_t size) {
    if (!builder_reserve(c, buffer, size)) return 0;
    if (size) memcpy(buffer->storage->bytes + buffer->size, bytes, size);
    buffer->size += size;
    if (buffer->storage) buffer->storage->bytes[buffer->size] = 0;
    return 1;
}
PearValue *pear_builder_op(PearContext *c, PearBuilderOp op, size_t count, PearValue *const *args) {
    if (!pear_ready(c)) return NULL;
    if (op == PEAR_BUILDER_CREATE) {
        if (!arity(c, count, 0)) return NULL;
        Builder *buffer = allocate(c, 1, sizeof(*buffer));
        PearValue *value = buffer ? resource_value(c, RESOURCE_BUILDER) : NULL;
        if (!value) { free(buffer); return NULL; }
        value->as.resource->state = buffer;
        return value;
    }
    int text = op == PEAR_BUILDER_APPEND, append = text || op == PEAR_BUILDER_APPEND_BYTES;
    if (!arity(c, count, append ? 2 : 1)) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_BUILDER);
    if (!resource) return NULL;
    Builder *buffer = resource->state;
    if (append) {
        if (!mutable(c, args[0]) || !require(c, args[1], text ? PEAR_STRING : PEAR_BYTES)) return NULL;
        if (!builder_append(c, buffer, args[1]->as.text.bytes, args[1]->as.text.size)) return NULL;
        return primitive_value(c, pear_unit());
    }
    if (op == PEAR_BUILDER_TO_BYTES)
        return primitive_value(c, pear_bytes((const uint8_t *)(buffer->storage ? buffer->storage->bytes : NULL), buffer->size));
    if (op == PEAR_BUILDER_DRAIN_BYTES) {
        if (!mutable(c, args[0])) return NULL;
        if (buffer->size <= 1) {
            PearValue *bytes = pear_bytes((const uint8_t *)(buffer->storage ? buffer->storage->bytes : NULL), buffer->size);
            if (!bytes) return primitive_value(c, NULL);
            buffer->size = 0;
            if (buffer->storage) buffer->storage->bytes[0] = 0;
            return primitive_value(c, bytes);
        }
        PearValue *bytes = value_new(PEAR_BYTES);
        if (!bytes) return primitive_value(c, NULL);
        bytes->as.text.bytes = buffer->storage->bytes;
        bytes->as.text.storage = buffer->storage;
        bytes->as.text.size = buffer->size;
        bytes->as.text.count = buffer->size;
        bytes->as.text.partial = 0;
        buffer->storage = NULL;
        buffer->size = 0;
        buffer->capacity = 0;
        return primitive_value(c, bytes);
    }
    if (op != PEAR_BUILDER_TO_TEXT) { pear_fail(c, "unknown Builder operation"); return NULL; }
    return text_result(c, buffer->storage ? buffer->storage->bytes : NULL, buffer->size,
        "std.data.DataError", "bytes are not valid UTF-8");
}

/* A std.json Value is the ordinary Pear value tree. Its opaque type guarantees the shape. */
static int json_text(PearContext *c, Buffer *out, const char *text, size_t n) {
    static const char hex[] = "0123456789abcdef";
    size_t start = 0;
    if (!buffer_append(c, out, "\"", 1)) return 0;
    for (size_t i = 0; i < n; ++i) {
        unsigned char ch = (unsigned char)text[i];
        if (ch >= 0x20 && ch != '"' && ch != '\\') continue;
        char escape[6] = {'\\', (char)ch, '0', '0', 0, 0};
        size_t size = 2;
        switch (ch) {
            case '"': case '\\': break;
            case '\n': escape[1] = 'n'; break;
            case '\r': escape[1] = 'r'; break;
            case '\t': escape[1] = 't'; break;
            default: escape[1] = 'u'; escape[4] = hex[ch >> 4]; escape[5] = hex[ch & 15]; size = 6; break;
        }
        if (!buffer_append(c, out, text + start, i - start) || !buffer_append(c, out, escape, size)) return 0;
        start = i + 1;
    }
    return buffer_append(c, out, text + start, n - start) && buffer_append(c, out, "\"", 1);
}
static int json_number(PearContext *c, Buffer *out, double number) {
    char text[40];
    int n = 0;
    for (int digits = 15; digits <= 17; ++digits) {
        n = snprintf(text, sizeof(text), "%.*g", digits, number);
        if (strtod(text, NULL) == number) break;
    }
    /* Keep the fraction so parsing the text again gives a float. */
    if (!strpbrk(text, ".e")) { text[n++] = '.'; text[n++] = '0'; }
    return buffer_append(c, out, text, (size_t)n);
}
static int json_print(PearContext *c, Buffer *out, const PearValue *v, unsigned depth) {
    char number[24];
    switch (v->tag) {
        case PEAR_UNIT: return buffer_append(c, out, "null", 4);
        case PEAR_BOOL: return v->as.boolean ? buffer_append(c, out, "true", 4) : buffer_append(c, out, "false", 5);
        case PEAR_INT: return buffer_append(c, out, number, (size_t)snprintf(number, sizeof(number), "%" PRId64, v->as.integer));
        case PEAR_NAT: return buffer_append(c, out, number, (size_t)snprintf(number, sizeof(number), "%" PRIu64, v->as.natural));
        case PEAR_FLOAT: return json_number(c, out, v->as.floating);
        case PEAR_STRING: return json_text(c, out, v->as.text.bytes, v->as.text.size);
        default: break;
    }
    if (depth == JSON_MAX_DEPTH) return -1;
    if (!buffer_append(c, out, v->tag == PEAR_MAP ? "{" : "[", 1)) return 0;
    for (size_t i = 0; i < v->as.sequence.count; ++i) {
        if (i && !buffer_append(c, out, ",", 1)) return 0;
        if (v->tag == PEAR_MAP) {
            const PearValue *key = v->as.sequence.keys[i];
            if (!json_text(c, out, key->as.text.bytes, key->as.text.size) || !buffer_append(c, out, ":", 1)) return 0;
        }
        int status = json_print(c, out, v->as.sequence.items[i], depth + 1);
        if (status != 1) return status;
    }
    return buffer_append(c, out, v->tag == PEAR_MAP ? "}" : "]", 1);
}
static const char *json_kind(const PearValue *v) {
    switch (v->tag) {
        case PEAR_UNIT: return "null";
        case PEAR_BOOL: return "bool";
        case PEAR_INT: case PEAR_NAT: return "int";
        case PEAR_FLOAT: return "float";
        case PEAR_STRING: return "string";
        case PEAR_LIST: return "list";
        default: return "map";
    }
}
#include "pear_document.c"
static PearValue *json_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    if (!strncmp(op, "doc_", 4) || !strncmp(op, "parser_", 7))
        return document_call(c, op, count, args);
    const char *type = "std.json.JsonError";
    int member = !strcmp(op, "field") || !strcmp(op, "item");
    if (!strcmp(op, "null")) return arity(c, count, 0) ? primitive_value(c, pear_unit()) : NULL;
    if (!arity(c, count, member ? 2 : 1)) return NULL;
    const PearValue *v = args[0];
    if (!strcmp(op, "parse")) {
        if (!require(c, v, PEAR_STRING)) return NULL;
        Json json = {c, v->as.text.bytes, v->as.text.bytes + v->as.text.size, 0, 0};
        PearValue *value = json_value(&json);
        if (value) json_space(&json);
        if (value && json.p == json.end) return primitive_result(c, 1, value);
        pear_drop(c, value);
        if (pear_context_failed(c)) return NULL;
        char message[64];
        snprintf(message, sizeof(message), "invalid JSON near byte %zu", (size_t)(json.p - v->as.text.bytes));
        return error_result(c, type, message);
    }
    if (!strcmp(op, "stringify")) {
        Buffer out = {0};
        int status = json_print(c, &out, v, 0);
        PearValue *result = status == 1 ? primitive_result(c, 1, pear_string(out.bytes, out.size)) :
            status ? error_result(c, type, "JSON value exceeds 128 levels") : NULL;
        free(out.bytes); return result;
    }
    if (!strcmp(op, "kind")) { const char *kind = json_kind(v); return primitive_value(c, pear_string(kind, strlen(kind))); }
    /* A checked Int or Float can still carry the tag of a narrower number. */
    if (!strcmp(op, "from_float")) {
        double number = pear_as_float(c, v);
        return isfinite(number) ? primitive_result(c, 1, pear_float(number)) :
            error_result(c, type, "JSON numbers must be finite");
    }
    if (!strcmp(op, "from_int")) return primitive_value(c, pear_int(pear_as_int(c, v)));
    if (!strncmp(op, "from_", 5)) return pear_clone(c, v);
    const PearValue *found = NULL;
    const char *message = NULL;
    if (!strcmp(op, "field")) {
        size_t i = v->tag == PEAR_MAP ? map_find(v, args[1]) : SIZE_MAX;
        if (i != SIZE_MAX) found = v->as.sequence.items[i];
        else message = v->tag == PEAR_MAP ? "JSON map has no such field" : "JSON value is not a map";
    } else if (!strcmp(op, "item")) {
        uint64_t i = pear_as_nat(c, args[1]);
        if (pear_context_failed(c)) return NULL;
        if (v->tag == PEAR_LIST && i < v->as.sequence.count) found = v->as.sequence.items[i];
        else message = v->tag == PEAR_LIST ? "JSON list index is out of bounds" : "JSON value is not a list";
    } else if (!strcmp(op, "as_int")) {
        if (v->tag == PEAR_INT) found = v;
        else message = "JSON value is not an integer in the Int range";
    } else if (!strcmp(op, "as_float")) {
        if (v->tag == PEAR_FLOAT) found = v;
        else if (v->tag == PEAR_INT || v->tag == PEAR_NAT) return primitive_result(c, 1, pear_float(pear_as_float(c, v)));
        else message = "JSON value is not a number";
    } else {
        static const struct { const char *op; PearTag tag; const char *message; } kinds[] = {
            {"as_bool", PEAR_BOOL, "JSON value is not a bool"}, {"as_string", PEAR_STRING, "JSON value is not a string"},
            {"as_list", PEAR_LIST, "JSON value is not a list"}, {"as_map", PEAR_MAP, "JSON value is not a map"},
        };
        for (size_t i = 0; i < sizeof(kinds) / sizeof(*kinds); ++i) if (!strcmp(op, kinds[i].op)) {
            if (v->tag == kinds[i].tag) found = v;
            else message = kinds[i].message;
        }
    }
    if (found) return primitive_result(c, 1, pear_clone(c, found));
    if (message) return error_result(c, type, message);
    pear_fail(c, "unknown JSON operation"); return NULL;
}

static int stdout_writer_flush_locked(PearContext *c, StdoutWriter *writer) {
    Shared *shared = c->shared;
    errno = 0;
    int descriptor = fileno(shared->output);
    int failed = fflush(shared->output) || descriptor < 0;
    int code = errno;
    size_t offset = 0;
    while (!failed && offset < writer->size) {
        ssize_t wrote = write(descriptor, writer->bytes + offset, writer->size - offset);
        if (wrote > 0) offset += (size_t)wrote;
        else if (wrote < 0 && errno == EINTR) continue;
        else { failed = 1; code = errno; }
    }
    if (!failed && fflush(shared->output)) { failed = 1; code = errno; }
    if (failed) {
        clearerr(shared->output);
        writer->failed = 1;
        writer->size = 0;
        errno = code;
        return 0;
    }
    writer->size = 0;
    return 1;
}

static PearValue *stdout_writer_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    const char *type = "std.cli.CliError";
    if (!strcmp(op, "stdout_writer")) {
        if (!arity(c, count, 1)) return NULL;
        uint64_t limit = pear_as_nat(c, args[0]);
        if (pear_context_failed(c)) return NULL;
        if (!limit || limit > STD_MAX_CHUNK)
            return error_result(c, type, "stdout buffer limit must be from 1 through 16777216");
        StdoutWriter *writer = allocate(c, 1, sizeof(*writer));
        if (!writer) return NULL;
        writer->bytes = allocate(c, (size_t)limit, 1);
        if (!writer->bytes) { free(writer); return NULL; }
        writer->capacity = (size_t)limit;
        PearValue *value = resource_value(c, RESOURCE_STDOUT_WRITER);
        if (!value) { free(writer->bytes); free(writer); return NULL; }
        value->as.resource->state = writer;
        return primitive_result(c, 1, value);
    }

    int writing = !strcmp(op, "write_all");
    if (!arity(c, count, writing ? 2 : 1) || !mutable(c, args[0])) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_STDOUT_WRITER);
    if (!resource) return NULL;
    StdoutWriter *writer = resource->state;
    if (!writer) return error_result(c, type, "stdout writer is unavailable");
    if (writer->failed) return error_result(c, type, "stdout writer failed after a partial output");
    if (writer->finished) return error_result(c, type, "stdout writer is finished");
    if (writing && !require(c, args[1], PEAR_BYTES)) return NULL;

    Shared *shared = c->shared;
    mutex_lock(&shared->output_mutex);
    if (writing) {
        const char *data = args[1]->as.text.bytes;
        size_t remaining = args[1]->as.text.size;
        while (remaining) {
            size_t available = writer->capacity - writer->size;
            size_t chunk = remaining < available ? remaining : available;
            memcpy(writer->bytes + writer->size, data, chunk);
            writer->size += chunk;
            data += chunk;
            remaining -= chunk;
            if (writer->size == writer->capacity && !stdout_writer_flush_locked(c, writer)) {
                int code = errno;
                mutex_unlock(&shared->output_mutex);
                return error_result(c, type, code ? strerror(code) : "stdout write failed");
            }
        }
        mutex_unlock(&shared->output_mutex);
        return primitive_result(c, 1, pear_unit());
    }

    int success = stdout_writer_flush_locked(c, writer);
    int code = errno;
    mutex_unlock(&shared->output_mutex);
    if (!success) return error_result(c, type, code ? strerror(code) : "stdout write failed");
    if (!strcmp(op, "finish")) writer->finished = 1;
    else if (strcmp(op, "flush")) return error_result(c, type, "unknown stdout writer operation");
    return primitive_result(c, 1, pear_unit());
}

#if !defined(__wasm__)
/* Streams bypass effect dispatch, so they must not open while Files is replaced or recorded. */
static int native_files(PearContext *c) {
    for (PearProviderScope *scope = c->providers; scope; scope = scope->previous)
        if (!strcmp(scope->effect, "std.files.Files")) return 0;
    return !atomic_load(&c->shared->recording_active);
}
static PearValue *stream_open(PearContext *c, const char *op, const char *type, const PearValue *name) {
    const char *path = c_string(c, name);
    if (!path) return NULL;
    if (!native_files(c)) return error_result(c, type, "file streams require the native Files provider without recording");
    int reader = !strcmp(op, "reader");
    int flags = reader ? O_RDONLY : O_WRONLY | O_CREAT | (!strcmp(op, "writer") ? O_TRUNC : O_APPEND);
    int descriptor = open(path, flags | O_CLOEXEC, 0666);
    if (descriptor < 0) return error_result(c, type, strerror(errno));
    FILE *file = fdopen(descriptor, reader ? "rb" : "wb");
    if (!file) { int code = errno; close(descriptor); return error_result(c, type, strerror(code)); }
    PearValue *value = resource_value(c, reader ? RESOURCE_READER : RESOURCE_WRITER);
    if (!value) { fclose(file); return NULL; }
    value->as.resource->state = file;
    return primitive_result(c, 1, value);
}
static PearValue *stream_read_line(PearContext *c, FILE *file, const char *type) {
    Buffer line = {0};
    PearValue *result = NULL;
    int ch = 0;
    while (ch != '\n' && (ch = getc_unlocked(file)) != EOF) {
        char byte = (char)ch;
        if (line.size == STD_MAX_CHUNK) { result = error_result(c, type, "line exceeds 16 MiB"); break; }
        if (line.size < line.capacity) line.bytes[line.size++] = byte;
        else if (!buffer_append(c, &line, &byte, 1)) break;
    }
    if (!result && !pear_context_failed(c)) {
        if (ch == EOF && ferror(file)) { result = error_result(c, type, strerror(errno)); clearerr(file); }
        else result = text_result(c, line.bytes, line.size, type, "line is not valid UTF-8");
    }
    free(line.bytes);
    return result;
}
#endif
static PearValue *stream_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    int stdout_operation = !strcmp(op, "stdout_writer") || !strcmp(op, "write_all") ||
        !strcmp(op, "flush") || !strcmp(op, "finish");
    const char *type = stdout_operation ? "std.cli.CliError" : "std.files.FileError";
    int pair = !strcmp(op, "read") || !strcmp(op, "write") || !strcmp(op, "write_all");
    size_t expected = !strcmp(op, "stdout_writer") ? 1 : pair ? 2 : 1;
    if (!arity(c, count, expected)) return NULL;
    if (stdout_operation) return stdout_writer_call(c, op, count, args);
#if defined(__wasm__)
    (void)args;
    return error_result(c, type, "capability unavailable: WebAssembly filesystem");
#else
    if (!strcmp(op, "reader") || !strcmp(op, "writer") || !strcmp(op, "appender")) return stream_open(c, op, type, args[0]);
    int writes = !strcmp(op, "write") || !strcmp(op, "close");
    if (!writes && strcmp(op, "read") && strcmp(op, "read_line")) { pear_fail(c, "unknown stream operation"); return NULL; }
    if (!mutable(c, args[0])) return NULL;
    Resource *resource = get_resource(c, args[0], writes ? RESOURCE_WRITER : RESOURCE_READER);
    if (!resource) return NULL;
    FILE *file = resource->state;
    if (!file) return error_result(c, type, "writer is closed");
    if (!strcmp(op, "read_line")) return stream_read_line(c, file, type);
    if (!strcmp(op, "close")) {
        int failed = ferror(file);
        resource->state = NULL;
        if (fclose(file)) return error_result(c, type, strerror(errno));
        return failed ? error_result(c, type, "file write failed") : primitive_result(c, 1, pear_unit());
    }
    if (writes) {
        if (!require(c, args[1], PEAR_BYTES)) return NULL;
        size_t size = args[1]->as.text.size;
        return fwrite(args[1]->as.text.bytes, 1, size, file) == size ? primitive_result(c, 1, pear_unit()) :
            error_result(c, type, strerror(errno));
    }
    uint64_t limit = pear_as_nat(c, args[1]);
    if (pear_context_failed(c)) return NULL;
    if (!limit || limit > STD_MAX_CHUNK) return error_result(c, type, "read limit must be from 1 through 16777216");
    char *data = malloc((size_t)limit);
    if (!data) { pear_fail(c, "out of memory"); return NULL; }
    size_t size = fread(data, 1, (size_t)limit, file);
    int code = !size && ferror(file) ? errno : 0;
    clearerr(file);
    PearValue *result = code ? error_result(c, type, strerror(code)) : primitive_result(c, 1, pear_bytes((const uint8_t *)data, size));
    free(data);
    return result;
#endif
}
static void std_resource_drop(Resource *resource) {
    if (!resource->state) return;
    if (resource->kind == RESOURCE_DOCUMENT) { document_free(resource->state); return; }
    if (resource->kind == RESOURCE_JSON_PARSER) { document_parser_free(resource->state); return; }
#if !defined(__wasm__)
    if (resource->kind == RESOURCE_READER || resource->kind == RESOURCE_WRITER) { fclose(resource->state); return; }
#endif
    if (resource->kind == RESOURCE_SECRET) secret_wipe(resource->state);
    if (resource->kind == RESOURCE_BUILDER) free(((Builder *)resource->state)->storage);
    if (resource->kind == RESOURCE_STDOUT_WRITER) free(((StdoutWriter *)resource->state)->bytes);
    free(resource->state);
}
