/* JSON documents retain validated source spans; cursors never contain pointers. */
typedef struct DocumentNode {
    size_t start, end, first, next;
    PearValue *key;
    char kind;
} DocumentNode;
typedef struct DocumentOptions {
    unsigned depth;
    enum { DOC_REJECT, DOC_FIRST, DOC_LAST } duplicates;
} DocumentOptions;
typedef struct Document {
    char *text;
    size_t length, count, capacity;
    DocumentNode *nodes;
    uint64_t identity, generation;
    DocumentOptions options;
} Document;
typedef struct DocumentParser {
    Buffer input;
    Document *ready;
    int status;
    size_t depth;
    DocumentOptions options;
    unsigned mode, in_string, escaped;
} DocumentParser;
typedef struct DocumentScan {
    PearContext *context;
    Document *document;
    size_t pos, size;
    const PearValue *select;
    size_t selected, end;
} DocumentScan;

enum { DOC_MORE, DOC_READY, DOC_EOF, DOC_INVALID };
static atomic_size_t document_next_identity = 1;

static void document_free(Document *doc) {
    if (!doc) return;
    for (size_t i = 0; i < doc->count; ++i) pear_drop(NULL, doc->nodes[i].key);
    free(doc->nodes);
    free(doc->text);
    free(doc);
}
static void document_parser_free(DocumentParser *parser) {
    if (!parser) return;
    free(parser->input.bytes);
    document_free(parser->ready);
    free(parser);
}
static int document_identity(uint64_t *id) {
    size_t next = atomic_load(&document_next_identity);
    while (next != SIZE_MAX) {
        if (atomic_compare_exchange_weak(&document_next_identity, &next, next + 1)) {
            *id = (uint64_t)next;
            return 1;
        }
    }
    return 0;
}
static void document_space(DocumentScan *s) {
    const char *text = s->document->text;
    while (s->pos < s->size && (text[s->pos] == ' ' || text[s->pos] == '\t' ||
           text[s->pos] == '\r' || text[s->pos] == '\n')) ++s->pos;
}
/* This only finds a complete frame. The completed frame is validated once. */
static int document_frame(DocumentParser *p, const char *bytes, size_t size, int eof, size_t *used) {
    while (*used < size) {
        unsigned char ch = (unsigned char)bytes[*used];
        if (!p->mode) {
            if (ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n') { ++*used; continue; }
            if (ch == '{' || ch == '[') { p->mode = 1; p->depth = 1; ++*used; continue; }
            if (ch == '"') { p->mode = 2; p->in_string = 1; ++*used; continue; }
            p->mode = 3;
        }
        if (p->mode == 3) {
            if (ch && strchr(" \t\r\n,]}", ch)) return DOC_READY;
            ++*used;
            continue;
        }
        ++*used;
        if (p->in_string) {
            if (p->escaped) p->escaped = 0;
            else if (ch == '\\') p->escaped = 1;
            else if (ch == '"') {
                p->in_string = 0;
                if (p->mode == 2) return DOC_READY;
            }
        } else if (ch == '"') p->in_string = 1;
        else if (ch == '{' || ch == '[') {
            if (++p->depth > p->options.depth) return DOC_INVALID;
        } else if (ch == '}' || ch == ']') {
            if (--p->depth == 0) return DOC_READY;
        }
    }
    if (!eof) return DOC_MORE;
    if (!p->mode) return DOC_EOF;
    if (p->mode == 3) return DOC_READY;
    return DOC_INVALID;
}
static size_t document_node(DocumentScan *s, char kind, size_t start) {
    Document *d = s->document;
    if (d->count == d->capacity) {
        size_t capacity = d->capacity ? d->capacity * 2 : 32;
        if (capacity < d->capacity || capacity > SIZE_MAX / sizeof(*d->nodes)) {
            pear_fail(s->context, "JSON document too large");
            return SIZE_MAX;
        }
        DocumentNode *nodes = realloc(d->nodes, capacity * sizeof(*nodes));
        if (!nodes) { pear_fail(s->context, "out of memory"); return SIZE_MAX; }
        d->nodes = nodes;
        d->capacity = capacity;
    }
    size_t id = d->count++;
    d->nodes[id] = (DocumentNode){start, 0, SIZE_MAX, SIZE_MAX, NULL, kind};
    return id;
}
static PearValue *document_string(DocumentScan *s) {
    const char *text = s->document->text;
    size_t start = s->pos++;
    while (s->pos < s->size) {
        char ch = text[s->pos++];
        if (ch == '\\') {
            if (s->pos == s->size) return NULL;
            ++s->pos;
        } else if (ch == '"') {
            Json json = {s->context, text + start, text + s->pos, 0, 0};
            return json_string(&json);
        }
    }
    return NULL;
}
static int document_value(DocumentScan *s, unsigned depth, size_t *out);
static int document_children(DocumentScan *s, unsigned depth, size_t node, int map) {
    Document *d = s->document;
    char close = map ? '}' : ']';
    size_t last = SIZE_MAX;
    ++s->pos;
    document_space(s);
    if (s->pos < s->size && d->text[s->pos] == close) { ++s->pos; return 1; }
    PearValue *seen = NULL, *key = NULL;
    if (map && d->options.duplicates == DOC_REJECT) {
        seen = pear_map(s->context, 0, NULL, NULL);
        if (!seen) return 0;
    }
    int complete = 0;
    while (s->pos < s->size) {
        if (map) {
            if (d->text[s->pos] != '"' || !(key = document_string(s))) break;
            if (seen) {
                uint32_t hash = 0;
                if (map_locate(seen, key, &hash) != SIZE_MAX) break;
                /* The temporary map only needs membership, not another allocation. */
                if (!map_append_owned(s->context, seen, retain_value(key), retain_value(key), hash)) break;
            }
            document_space(s);
            if (s->pos == s->size || d->text[s->pos++] != ':') break;
            document_space(s);
        }
        size_t child, start = s->pos;
        if (!document_value(s, depth + 1, &child)) break;
        if (s->select) {
            if (depth == 1 && key && pear_equal(key, s->select) &&
                (!s->end || d->options.duplicates == DOC_LAST)) {
                s->selected = start;
                s->end = s->pos;
            }
            pear_drop(s->context, key);
        } else {
            d->nodes[child].key = key;
            if (last == SIZE_MAX) d->nodes[node].first = child;
            else d->nodes[last].next = child;
            last = child;
        }
        key = NULL;
        document_space(s);
        if (s->pos == s->size) break;
        if (d->text[s->pos] == close) { ++s->pos; complete = 1; break; }
        if (d->text[s->pos++] != ',') break;
        document_space(s);
    }
    pear_drop(s->context, key);
    pear_drop(s->context, seen);
    return complete;
}
static int document_value(DocumentScan *s, unsigned depth, size_t *out) {
    Document *d = s->document;
    document_space(s);
    if (s->pos == s->size || depth > d->options.depth) return 0;
    size_t start = s->pos;
    char ch = d->text[s->pos];
    char kind = ch == '{' ? 'm' : ch == '[' ? 'l' : ch == '"' ? 's' :
                ch == 't' || ch == 'f' ? 'b' : ch == 'n' ? 'z' : 'n';
    size_t node = s->select ? 0 : document_node(s, kind, start);
    if (node == SIZE_MAX) return 0;
    if (ch == '"') {
        PearValue *value = document_string(s);
        if (!value) return 0;
        pear_drop(s->context, value);
    } else if (ch == '{' || ch == '[') {
        if (!document_children(s, depth, node, ch == '{')) return 0;
    } else if (ch == 't' || ch == 'f' || ch == 'n') {
        const char *word = ch == 't' ? "true" : ch == 'f' ? "false" : "null";
        size_t length = strlen(word), available = s->size - s->pos;
        if (available < length || memcmp(d->text + s->pos, word, length)) return 0;
        s->pos += length;
    } else {
        size_t p = s->pos;
        if (d->text[p] == '-' && ++p == s->size) return 0;
        if (d->text[p] == '0') ++p;
        else if (d->text[p] >= '1' && d->text[p] <= '9') {
            do ++p; while (p < s->size && d->text[p] >= '0' && d->text[p] <= '9');
        } else return 0;
        if (p < s->size && d->text[p] == '.') {
            if (++p == s->size || d->text[p] < '0' || d->text[p] > '9') return 0;
            do ++p; while (p < s->size && d->text[p] >= '0' && d->text[p] <= '9');
        }
        if (p < s->size && (d->text[p] == 'e' || d->text[p] == 'E')) {
            if (++p == s->size) return 0;
            if ((d->text[p] == '+' || d->text[p] == '-') && ++p == s->size) return 0;
            if (d->text[p] < '0' || d->text[p] > '9') return 0;
            do ++p; while (p < s->size && d->text[p] >= '0' && d->text[p] <= '9');
        }
        s->pos = p;
    }
    if (!s->select) d->nodes[node].end = s->pos;
    *out = node;
    return 1;
}
static int document_complete(DocumentScan *scan) {
    size_t root;
    if (!document_value(scan, 1, &root)) return 0;
    document_space(scan);
    return scan->pos == scan->size;
}
static Document *document_parse(PearContext *c, const char *text, size_t size, DocumentOptions options) {
    Document *d = calloc(1, sizeof(*d));
    if (!d) { pear_fail(c, "out of memory"); return NULL; }
    d->text = copy_string(text ? text : "", size);
    if (!d->text) { free(d); pear_fail(c, "out of memory"); return NULL; }
    d->length = size;
    d->options = options;
    DocumentScan scan = {.context = c, .document = d, .size = size};
    if (!document_complete(&scan)) { document_free(d); return NULL; }
    return d;
}
static PearValue *document_error(PearContext *c, const char *message) {
    return error_result(c, "std.json.JsonError", message);
}
static PearValue *document_wrap(PearContext *c, Document *doc) {
    if (!doc->identity && !document_identity(&doc->identity)) {
        document_free(doc); pear_fail(c, "JSON document identities exhausted"); return NULL;
    }
    PearValue *value = resource_value(c, RESOURCE_DOCUMENT);
    if (!value) { document_free(doc); return NULL; }
    value->as.resource->state = doc;
    return value;
}
static PearValue *document_cursor(PearContext *c, const Document *d, size_t node) {
    PearValue *cursor = primitive_value(c, value_new(PEAR_JSON_CURSOR));
    if (!cursor) return NULL;
    cursor->as.cursor.identity = d->identity;
    cursor->as.cursor.generation = d->generation;
    cursor->as.cursor.node = node;
    return cursor;
}
static int document_cursor_index(const Document *d, const PearValue *cursor, size_t *out) {
    if (!cursor || cursor->tag != PEAR_JSON_CURSOR || cursor->as.cursor.identity != d->identity ||
        cursor->as.cursor.generation != d->generation || cursor->as.cursor.node >= d->count) return 0;
    *out = cursor->as.cursor.node;
    return 1;
}
static PearValue *document_child(PearContext *c, const Document *d, const DocumentNode *n,
                                 int field, PearValue *key) {
    if (n->kind != (field ? 'm' : 'l')) return document_error(c, "JSON cursor has wrong kind");
    if (field && !require(c, key, PEAR_STRING)) return NULL;
    uint64_t index = field ? 0 : pear_as_nat(c, key);
    if (pear_context_failed(c)) return NULL;
    size_t child = SIZE_MAX;
    for (size_t i = n->first; i != SIZE_MAX; i = d->nodes[i].next) {
        if (field ? pear_equal(d->nodes[i].key, key) : index-- == 0) {
            child = i;
            if (!field || d->options.duplicates != DOC_LAST) break;
        }
    }
    return child == SIZE_MAX ? document_error(c, "JSON member not found") :
           primitive_result(c, 1, document_cursor(c, d, child));
}
static PearValue *document_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    DocumentOptions options = {128, DOC_REJECT};
    int parser_options = !strcmp(op, "parser_options");
    int doc_options = !strcmp(op, "doc_options");
    int select = !strcmp(op, "doc_select");
    if (parser_options || doc_options || select) {
        size_t offset = parser_options ? 0 : select ? 2 : 1;
        if (!arity(c, count, offset + 2) || !require(c, args[offset + 1], PEAR_STRING)) return NULL;
        uint64_t depth = pear_as_nat(c, args[offset]);
        if (pear_context_failed(c)) return NULL;
        if (!depth || depth > 128) return document_error(c, "JSON depth must be from 1 through 128");
        options.depth = (unsigned)depth;
        PearValue *policy = args[offset + 1];
        if (text_equal(policy, "first")) options.duplicates = DOC_FIRST;
        else if (text_equal(policy, "last")) options.duplicates = DOC_LAST;
        else if (!text_equal(policy, "reject")) return document_error(c, "expected reject, first or last");
    }
    if (parser_options || !strcmp(op, "parser_new")) {
        if (!parser_options && !arity(c, count, 0)) return NULL;
        DocumentParser *parser = allocate(c, 1, sizeof(*parser));
        if (!parser) return NULL;
        parser->options = options;
        PearValue *value = resource_value(c, RESOURCE_JSON_PARSER);
        if (!value) { free(parser); return NULL; }
        value->as.resource->state = parser;
        return parser_options ? primitive_result(c, 1, value) : value;
    }
    if (select) {
        if (!require(c, args[0], PEAR_STRING) || !require(c, args[1], PEAR_STRING)) return NULL;
        Document source = {.text = args[0]->as.text.bytes, .options = options};
        DocumentScan scan = {.context = c, .document = &source, .size = args[0]->as.text.size, .select = args[1]};
        if (!document_complete(&scan)) return pear_context_failed(c) ? NULL : document_error(c, "invalid JSON document");
        if (!scan.end) return document_error(c, "JSON member not found");
        return primitive_result(c, 1, pear_string(source.text + scan.selected, scan.end - scan.selected));
    }
    if (doc_options || !strcmp(op, "doc_parse")) {
        if ((!doc_options && !arity(c, count, 1)) || !require(c, args[0], PEAR_STRING)) return NULL;
        Document *d = document_parse(c, args[0]->as.text.bytes, args[0]->as.text.size, options);
        if (!d) return pear_context_failed(c) ? NULL : document_error(c, "invalid JSON document");
        return primitive_result(c, 1, document_wrap(c, d));
    }
    if (!strncmp(op, "parser_", 7)) {
        size_t expected = !strcmp(op, "parser_feed") ? 3 : 1;
        if (!arity(c, count, expected)) return NULL;
        Resource *resource = get_resource(c, args[0], RESOURCE_JSON_PARSER);
        if (!resource) return NULL;
        DocumentParser *p = resource->state;
        if (!strcmp(op, "parser_status")) {
            const char *status = p->status == DOC_MORE ? "need_more" : p->status == DOC_READY ? "ready" :
                                 p->status == DOC_EOF ? "eof" : "error";
            return primitive_value(c, pear_string(status, strlen(status)));
        }
        if (!mutable(c, args[0])) return NULL;
        if (!strcmp(op, "parser_finish")) {
            if (p->status != DOC_READY || !p->ready) return document_error(c, "parser has no completed document");
            Document *d = p->ready; p->ready = NULL; p->status = DOC_EOF;
            return primitive_result(c, 1, document_wrap(c, d));
        }
        if (strcmp(op, "parser_feed")) { pear_fail(c, "unknown JSON parser operation"); return NULL; }
        if (p->status != DOC_MORE) return document_error(c, "parser is already finished");
        if (!require(c, args[1], PEAR_BYTES) || !require(c, args[2], PEAR_BOOL)) return NULL;
        size_t used = 0;
        int status = document_frame(p, args[1]->as.text.bytes, args[1]->as.text.size, args[2]->as.boolean, &used);
        if (used && !buffer_append(c, &p->input, args[1]->as.text.bytes, used)) return NULL;
        if (status == DOC_READY) {
            p->ready = document_parse(c, p->input.bytes, p->input.size, p->options);
            if (!p->ready) status = DOC_INVALID;
        }
        if (status != DOC_MORE) { free(p->input.bytes); p->input = (Buffer){0}; }
        p->status = status;
        if (pear_context_failed(c)) return NULL;
        if (status == DOC_INVALID) return document_error(c, "invalid JSON input");
        return primitive_result(c, 1, pear_nat(used));
    }
    if (!strcmp(op, "doc_replace")) {
        if (!arity(c, count, 3)) return NULL;
        Resource *resource = get_resource(c, args[0], RESOURCE_DOCUMENT);
        if (!resource) return NULL;
        Document *d = resource->state;
        size_t node;
        if (!document_cursor_index(d, args[1], &node)) return document_error(c, "invalid or stale JSON cursor");
        DocumentNode *n = &d->nodes[node];
        if (!mutable(c, args[0]) || !require(c, args[2], PEAR_STRING)) return NULL;
        if (d->generation == UINT64_MAX) return document_error(c, "JSON cursor generations exhausted");
        Document *check = document_parse(c, args[2]->as.text.bytes, args[2]->as.text.size, d->options);
        if (!check) return pear_context_failed(c) ? NULL : document_error(c, "invalid replacement");
        document_free(check);
        Buffer text = {0};
        int built = buffer_append(c, &text, d->text, n->start) &&
                    buffer_append(c, &text, args[2]->as.text.bytes, args[2]->as.text.size) &&
                    buffer_append(c, &text, d->text + n->end, d->length - n->end);
        if (!built) { free(text.bytes); return NULL; }
        Document *replacement = document_parse(c, text.bytes, text.size, d->options);
        free(text.bytes);
        if (!replacement) return pear_context_failed(c) ? NULL : document_error(c, "invalid replacement");
        PearValue *result = primitive_result(c, 1, pear_unit());
        if (!result) { document_free(replacement); return NULL; }
        replacement->identity = d->identity; replacement->generation = d->generation + 1;
        resource->state = replacement; document_free(d);
        return result;
    }
    static const struct { const char *name; PearJsonLookup operation; } reads[] = {
        {"doc_field", PEAR_JSON_FIELD}, {"doc_item", PEAR_JSON_ITEM}, {"doc_root", PEAR_JSON_ROOT},
        {"doc_next", PEAR_JSON_NEXT}, {"doc_kind", PEAR_JSON_KIND}, {"doc_emit", PEAR_JSON_EMIT},
        {"doc_number", PEAR_JSON_NUMBER}, {"doc_bool", PEAR_JSON_BOOL}, {"doc_string", PEAR_JSON_STRING},
        {"doc_int", PEAR_JSON_INT}, {"doc_float", PEAR_JSON_FLOAT}
    };
    for (size_t i = 0; i < sizeof(reads) / sizeof(*reads); ++i)
        if (!strcmp(op, reads[i].name)) return pear_json_lookup(c, reads[i].operation, count, args);
    pear_fail(c, "unknown JSON document operation"); return NULL;
}
PearValue *pear_json_lookup(PearContext *c, PearJsonLookup op, size_t count, PearValue *const *args) {
    int child = op == PEAR_JSON_FIELD || op == PEAR_JSON_ITEM;
    if (!pear_ready(c) || !arity(c, count, child ? 3 : op == PEAR_JSON_ROOT ? 1 : 2)) return NULL;
    Resource *resource = get_resource(c, args[0], RESOURCE_DOCUMENT);
    if (!resource) return NULL;
    Document *d = resource->state;
    if (op == PEAR_JSON_ROOT) return primitive_value(c, document_cursor(c, d, 0));
    size_t node;
    if (!document_cursor_index(d, args[1], &node)) return document_error(c, "invalid or stale JSON cursor");
    const DocumentNode *n = &d->nodes[node];
    if (child) return document_child(c, d, n, op == PEAR_JSON_FIELD, args[2]);
    if (op == PEAR_JSON_NEXT) {
        return n->next == SIZE_MAX ? document_error(c, "no next JSON member") :
               primitive_result(c, 1, document_cursor(c, d, n->next));
    }
    if (op == PEAR_JSON_KIND) {
        const char *kind = n->kind == 'm' ? "map" : n->kind == 'l' ? "list" :
                           n->kind == 's' ? "string" : n->kind == 'b' ? "bool" :
                           n->kind == 'z' ? "null" : "number";
        return primitive_result(c, 1, pear_string(kind, strlen(kind)));
    }
    if (op == PEAR_JSON_EMIT || op == PEAR_JSON_NUMBER) {
        if (op == PEAR_JSON_NUMBER && n->kind != 'n') return document_error(c, "JSON cursor is not a number");
        return primitive_result(c, 1, pear_string(d->text + n->start, n->end - n->start));
    }
    if (op == PEAR_JSON_BOOL) {
        if (n->kind != 'b') return document_error(c, "JSON cursor is not a bool");
        return primitive_result(c, 1, pear_bool(d->text[n->start] == 't'));
    }
    if (op == PEAR_JSON_STRING) {
        if (n->kind != 's') return document_error(c, "JSON cursor is not a string");
        Json json = {c, d->text + n->start, d->text + n->end, 0, 0};
        return primitive_result(c, 1, json_string(&json));
    }
    if (op == PEAR_JSON_INT || op == PEAR_JSON_FLOAT) {
        if (n->kind != 'n') return document_error(c, "JSON cursor is not a number");
        Json json = {c, d->text + n->start, d->text + n->end, 0, 0};
        PearValue *number = json_value(&json);
        if (!number) return pear_context_failed(c) ? NULL : document_error(c, "JSON number is out of range");
        if (op == PEAR_JSON_INT) {
            if (number->tag != PEAR_INT) { pear_drop(c, number); return document_error(c, "JSON number is not an Int"); }
        } else {
            double value = pear_as_float(c, number);
            pear_drop(c, number); number = pear_float(value);
        }
        return primitive_result(c, 1, number);
    }
    pear_fail(c, "unknown JSON document operation"); return NULL;
}
