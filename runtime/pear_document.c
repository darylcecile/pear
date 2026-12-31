/* JSON documents retain validated source spans; cursors never contain pointers. */
typedef struct DocumentKey {
    const char *bytes;
    size_t size;
    PearValue *owner;
} DocumentKey;
typedef struct DocumentNode {
    size_t start, end, first, next;
    union { PearValue *owner; const char *plain; } key;
    uint32_t plain_length;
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
typedef struct DocumentPath {
    PearValue *const *parts;
    size_t count, matched, visited, start, end;
} DocumentPath;
typedef struct DocumentScan {
    PearContext *context;
    Document *document;
    size_t pos, size;
    DocumentPath *paths;
    size_t path_count;
    int field_only;
    PearValue *compact;
    size_t copied, written;
} DocumentScan;

enum { DOC_MORE, DOC_READY, DOC_EOF, DOC_INVALID };
static atomic_size_t document_next_identity = 1;

static void document_free(Document *doc) {
    if (!doc) return;
    for (size_t i = 0; i < doc->count; ++i)
        if (!doc->nodes[i].plain_length && doc->nodes[i].key.owner) pear_drop(NULL, doc->nodes[i].key.owner);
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
static void document_skip_space(DocumentScan *s) {
    const char *text = s->document->text;
    while (s->pos < s->size && (text[s->pos] == ' ' || text[s->pos] == '\t' ||
           text[s->pos] == '\r' || text[s->pos] == '\n')) ++s->pos;
}
static void document_space(DocumentScan *s) {
    size_t start = s->pos;
    document_skip_space(s);
    if (s->compact && (start != s->pos || s->pos == s->size)) {
        size_t length = start - s->copied;
        memcpy(s->compact->as.text.bytes + s->written, s->document->text + s->copied, length);
        s->written += length;
        s->copied = s->pos;
    }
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
    d->nodes[id] = (DocumentNode){.start = start, .first = SIZE_MAX, .next = SIZE_MAX, .kind = kind};
    return id;
}
/* Plain keys point into the document. Escapes and duplicate checks need decoded owners. */
static int document_string(DocumentScan *s, DocumentKey *key, int owned) {
    const char *text = s->document->text;
    size_t start = s->pos++;
    int escaped = 0;
    while (s->pos < s->size) {
        unsigned char ch = (unsigned char)text[s->pos++];
        if (ch < 0x20) return 0;
        if (ch == '\\') {
            if (s->pos == s->size) return 0;
            escaped = 1;
            ++s->pos;
        } else if (ch == '"') {
            size_t size = s->pos - start - 2, scalars;
            if (!escaped) {
                const char *bytes = text + start + 1;
                if (!utf8_count(bytes, size, &scalars)) return 0;
                if (!key) return 1;
                PearValue *owner = NULL;
                if (owned || size >= UINT32_MAX) {
                    owner = primitive_value(s->context, text_copy(PEAR_STRING, bytes, size, scalars));
                    if (!owner) return 0;
                }
                *key = (DocumentKey){bytes, size, owner};
                return 1;
            }
            Json json = {s->context, text + start, text + s->pos, 0, 0};
            PearValue *value = json_string(&json);
            if (!value) return 0;
            if (key) *key = (DocumentKey){value->as.text.bytes, value->as.text.size, value};
            else pear_drop(s->context, value);
            return 1;
        }
    }
    return 0;
}
static void document_enter(DocumentScan *s, unsigned depth, DocumentKey key) {
    for (size_t i = 0; i < s->path_count; ++i) {
        DocumentPath *path = &s->paths[i];
        if (path->matched != depth - 1 || path->count < depth) continue;
        /* Under first, even an empty or non-container parent settles its prefix. */
        if (s->document->options.duplicates == DOC_FIRST && path->visited >= depth) continue;
        const PearValue *part = path->parts[depth - 1];
        if (part->as.text.size != key.size || memcmp(part->as.text.bytes, key.bytes, key.size)) continue;
        path->matched = path->visited = depth;
        /* A later parent replaces the entire subtree, even if a child is absent. */
        path->end = 0;
    }
}
static int document_has_paths(const DocumentScan *s, unsigned depth, int map) {
    if (!map && s->field_only) return 0;
    for (size_t i = 0; i < s->path_count; ++i)
        if (s->paths[i].matched == depth - 1 && s->paths[i].count >= depth) return 1;
    return 0;
}
static void document_leave(DocumentScan *s, unsigned depth, size_t start) {
    for (size_t i = 0; i < s->path_count; ++i) {
        DocumentPath *path = &s->paths[i];
        if (path->matched != depth) continue;
        if (path->count == depth) {
            path->start = start;
            path->end = s->pos;
        }
        if (depth) --path->matched;
    }
}
static int document_value(DocumentScan *s, unsigned depth, size_t *out);
static void document_link(Document *d, size_t parent, size_t *last, size_t child) {
    if (*last == SIZE_MAX) d->nodes[parent].first = child;
    else d->nodes[*last].next = child;
    *last = child;
}
/* Full arrays only link nodes. Keep key and projection state out of this loop. */
static int document_array(DocumentScan *s, unsigned depth, size_t node) {
    Document *d = s->document;
    size_t last = SIZE_MAX;
    while (s->pos < s->size) {
        size_t child;
        if (!document_value(s, depth + 1, &child)) return 0;
        document_link(d, node, &last, child);
        document_skip_space(s);
        if (s->pos == s->size) return 0;
        if (d->text[s->pos] == ']') { ++s->pos; return 1; }
        if (d->text[s->pos++] != ',') return 0;
        document_skip_space(s);
    }
    return 0;
}
static int document_children(DocumentScan *s, unsigned depth, size_t node, int map) {
    Document *d = s->document;
    char close = map ? '}' : ']';
    ++s->pos;
    document_space(s);
    if (s->pos < s->size && d->text[s->pos] == close) { ++s->pos; return 1; }
    int scan_only = s->paths || s->compact;
    if (!map && !scan_only) return document_array(s, depth, node);
    size_t last = SIZE_MAX, index = 0;
    int match = document_has_paths(s, depth, map);
    PearValue *seen = NULL;
    DocumentKey key = {0};
    if (map && d->options.duplicates == DOC_REJECT) {
        seen = pear_map(s->context, 0, NULL, NULL);
        if (!seen) return 0;
    }
    int complete = 0;
    while (s->pos < s->size) {
        if (map) {
            if (d->text[s->pos] != '"' || !document_string(s, &key, seen != NULL)) break;
            if (seen) {
                uint32_t hash = 0;
                if (map_locate(seen, key.owner, &hash) != SIZE_MAX) break;
                if (!map_append_owned(s->context, seen, retain_value(key.owner), retain_value(key.owner), hash)) break;
            }
            document_space(s);
            if (s->pos == s->size || d->text[s->pos++] != ':') break;
            document_space(s);
            if (match) document_enter(s, depth, key);
        } else if (match) {
            char digits[3 * sizeof(size_t) + 1];
            size_t length = (size_t)snprintf(digits, sizeof(digits), "%zu", index++);
            document_enter(s, depth, (DocumentKey){digits, length, NULL});
        }
        size_t child, start = s->pos;
        if (!document_value(s, depth + 1, &child)) break;
        if (scan_only) {
            if (match) document_leave(s, depth, start);
            pear_drop(s->context, key.owner);
        } else {
            if (key.owner) d->nodes[child].key.owner = key.owner;
            else {
                /* Include the closing quote so an empty key also has nonzero length. */
                d->nodes[child].key.plain = key.bytes;
                d->nodes[child].plain_length = (uint32_t)key.size + 1;
            }
            document_link(d, node, &last, child);
        }
        key = (DocumentKey){0};
        document_space(s);
        if (s->pos == s->size) break;
        if (d->text[s->pos] == close) { ++s->pos; complete = 1; break; }
        if (d->text[s->pos++] != ',') break;
        document_space(s);
    }
    pear_drop(s->context, key.owner);
    pear_drop(s->context, seen);
    return complete;
}
static int document_value(DocumentScan *s, unsigned depth, size_t *out) {
    Document *d = s->document;
    if (s->pos == s->size || depth > d->options.depth) return 0;
    size_t start = s->pos;
    char ch = d->text[s->pos];
    char kind = ch == '{' ? 'm' : ch == '[' ? 'l' : ch == '"' ? 's' :
                ch == 't' || ch == 'f' ? 'b' : ch == 'n' ? 'z' : 'n';
    int scan_only = s->paths || s->compact;
    size_t node = scan_only ? 0 : document_node(s, kind, start);
    if (node == SIZE_MAX) return 0;
    if (ch == '"') {
        if (!document_string(s, NULL, 0)) return 0;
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
    if (!scan_only) d->nodes[node].end = s->pos;
    if (depth == 1 && s->path_count) document_leave(s, 0, start);
    *out = node;
    return 1;
}
static int document_complete(DocumentScan *scan) {
    size_t root;
    document_space(scan);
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
static int document_key_equal(const DocumentNode *node, const PearValue *key) {
    if (!node->plain_length) return pear_equal(node->key.owner, key);
    size_t size = node->plain_length - 1;
    return size == key->as.text.size && !memcmp(node->key.plain, key->as.text.bytes, size);
}
static PearValue *document_child(PearContext *c, const Document *d, const DocumentNode *n,
                                 int field, PearValue *key) {
    if (n->kind != (field ? 'm' : 'l')) return document_error(c, "JSON cursor has wrong kind");
    if (field && !require(c, key, PEAR_STRING)) return NULL;
    uint64_t index = field ? 0 : pear_as_nat(c, key);
    if (pear_context_failed(c)) return NULL;
    size_t child = SIZE_MAX;
    for (size_t i = n->first; i != SIZE_MAX; i = d->nodes[i].next) {
        if (field ? document_key_equal(&d->nodes[i], key) : index-- == 0) {
            child = i;
            if (!field || d->options.duplicates != DOC_LAST) break;
        }
    }
    return child == SIZE_MAX ? document_error(c, "JSON member not found") :
           primitive_result(c, 1, document_cursor(c, d, child));
}
static PearValue *document_paths(PearContext *c, DocumentScan *scan, PearValue *paths) {
    if (!require(c, paths, PEAR_LIST)) return NULL;
    size_t count = paths->as.sequence.count;
    DocumentPath *items = allocate(c, count, sizeof(*items));
    if (!items) return NULL;
    PearValue *result = NULL;
    for (size_t i = 0; i < count; ++i) {
        PearValue *path = paths->as.sequence.items[i];
        if (!require(c, path, PEAR_LIST)) goto done;
        items[i].parts = path->as.sequence.items;
        items[i].count = path->as.sequence.count;
        for (size_t j = 0; j < items[i].count; ++j)
            if (!require(c, items[i].parts[j], PEAR_STRING)) goto done;
    }
    scan->paths = items;
    scan->path_count = count;
    if (!document_complete(scan)) {
        if (!pear_context_failed(c)) result = document_error(c, "invalid JSON document");
        goto done;
    }
    PearValue *list = pear_sequence(c, PEAR_LIST, 0, NULL);
    if (!list) goto done;
    for (size_t i = 0; i < count; ++i) {
        DocumentPath *path = &items[i];
        size_t length = path->end ? path->end - path->start : 0;
        if (!append_owned(c, list, pear_string(scan->document->text + path->start, length))) {
            pear_drop(c, list);
            goto done;
        }
    }
    result = primitive_result(c, 1, list);
done:
    free(items);
    return result;
}
static PearValue *document_write(PearContext *c, PearValue *const *args, int decode) {
    Resource *output = get_resource(c, args[0], RESOURCE_BUILDER);
    if (!output || !mutable(c, args[0])) return NULL;
    Resource *resource = get_resource(c, args[1], RESOURCE_DOCUMENT);
    if (!resource) return NULL;
    Document *d = resource->state;
    size_t node;
    if (!document_cursor_index(d, args[2], &node)) return document_error(c, "invalid or stale JSON cursor");
    DocumentNode *n = &d->nodes[node];
    if (decode && n->kind != 's') return document_error(c, "JSON cursor is not a string");
    Builder *buffer = output->state;
    const char *text = d->text + n->start;
    size_t length = n->end - n->start;
    if (!decode) {
        if (!builder_append(c, buffer, text, length)) return NULL;
    } else if (!memchr(text + 1, '\\', length - 2)) {
        if (!builder_append(c, buffer, text + 1, length - 2)) return NULL;
    } else {
        if (!builder_reserve(c, buffer, length)) return NULL;
        Json json = {c, text + 1, text + length, 0, 0};
        char *dest = buffer->storage->bytes + buffer->size;
        size_t written = json_decode_string(&json, dest);
        if (json.invalid) { *dest = 0; return document_error(c, "invalid JSON string"); }
        dest[written] = 0;
        buffer->size += written;
    }
    return primitive_result(c, 1, pear_unit());
}
static PearValue *document_call(PearContext *c, const char *op, size_t count, PearValue *const *args) {
    DocumentOptions options = {128, DOC_REJECT};
    int parser_options = !strcmp(op, "parser_options");
    int doc_options = !strcmp(op, "doc_options");
    int select = !strcmp(op, "doc_select");
    int paths = !strcmp(op, "doc_paths"), minify = !strcmp(op, "doc_minify");
    if (parser_options || doc_options || select || paths || minify) {
        size_t offset = parser_options ? 0 : (select || paths) ? 2 : 1;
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
    if (select || paths || minify) {
        if (!require(c, args[0], PEAR_STRING)) return NULL;
        Document source = {.text = args[0]->as.text.bytes, .options = options};
        DocumentScan scan = {.context = c, .document = &source, .size = args[0]->as.text.size};
        if (paths) return document_paths(c, &scan, args[1]);
        if (minify) {
            PearValue *compact = primitive_value(c, text_new(PEAR_STRING, scan.size, 0));
            if (!compact) return NULL;
            scan.compact = compact;
            if (!document_complete(&scan)) {
                pear_drop(c, compact);
                return pear_context_failed(c) ? NULL : document_error(c, "invalid JSON document");
            }
            compact->as.text.bytes[scan.written] = 0;
            compact->as.text.size = scan.written;
            compact->as.text.count = utf8_scalars(compact->as.text.bytes, scan.written);
            return primitive_result(c, 1, compact);
        }
        if (!require(c, args[1], PEAR_STRING)) return NULL;
        DocumentPath path = {.parts = args + 1, .count = 1};
        scan.paths = &path;
        scan.path_count = scan.field_only = 1;
        if (!document_complete(&scan)) return pear_context_failed(c) ? NULL : document_error(c, "invalid JSON document");
        if (!path.end) return document_error(c, "JSON member not found");
        return primitive_result(c, 1, pear_string(source.text + path.start, path.end - path.start));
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
        {"doc_int", PEAR_JSON_INT}, {"doc_float", PEAR_JSON_FLOAT},
        {"doc_write", PEAR_JSON_WRITE}, {"doc_write_string", PEAR_JSON_WRITE_STRING}
    };
    for (size_t i = 0; i < sizeof(reads) / sizeof(*reads); ++i)
        if (!strcmp(op, reads[i].name)) return pear_json_lookup(c, reads[i].operation, count, args);
    pear_fail(c, "unknown JSON document operation"); return NULL;
}
PearValue *pear_json_lookup(PearContext *c, PearJsonLookup op, size_t count, PearValue *const *args) {
    int child = op == PEAR_JSON_FIELD || op == PEAR_JSON_ITEM;
    int write = op == PEAR_JSON_WRITE || op == PEAR_JSON_WRITE_STRING;
    size_t expected = child || write ? 3 : op == PEAR_JSON_ROOT ? 1 : 2;
    if (!pear_ready(c) || !arity(c, count, expected)) return NULL;
    if (write) return document_write(c, args, op == PEAR_JSON_WRITE_STRING);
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
