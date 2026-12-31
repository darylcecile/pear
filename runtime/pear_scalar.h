#ifndef PEAR_SCALAR_H
#define PEAR_SCALAR_H

#include "pear_runtime.h"

#ifdef __cplusplus
extern "C" {
#endif

/* An unboxed Unit, Bool, Int, Nat or Float for compiler-generated code.
 * It carries the run-time tag because a checked Int can hold a Nat constant,
 * and the frozen flag because copies of a frozen value stay frozen.
 * A negative tag never reaches a box: PEAR_NO_SCALAR means the context has
 * failed, and PEAR_OMITTED selects a parameter default. */
typedef struct PearScalar {
    int32_t tag;
    uint32_t frozen;
    union { int64_t integer; uint64_t natural; double floating; } as;
} PearScalar;
enum { PEAR_NO_SCALAR = -1, PEAR_OMITTED = -2 };

typedef enum PearOperator {
    PEAR_ADD, PEAR_SUBTRACT, PEAR_MULTIPLY, PEAR_DIVIDE, PEAR_REMAINDER, PEAR_POWER,
    PEAR_EQUAL, PEAR_NOT_EQUAL, PEAR_LESS, PEAR_LESS_EQUAL, PEAR_GREATER, PEAR_GREATER_EQUAL,
    PEAR_IN, PEAR_AND, PEAR_OR, PEAR_IMPLIES, PEAR_NO_OPERATOR
} PearOperator;

/* unbox fails the context for a missing or non-scalar value. The owned form
 * also consumes its argument. box returns a new owner. */
PearScalar pear_unbox(PearContext *context, const PearValue *value);
PearScalar pear_unbox_owned(PearContext *context, PearValue *owned);
PearValue *pear_box(PearScalar value);
/* Compiler-only bridge for plain objects with scalar fields. Unboxing borrows
 * the object and returns its frozen flag. Ignore fields on context failure. */
PearValue *pear_box_fields(PearContext *context, const char *class_name, size_t count,
                           const char *const *names, const PearScalar *fields, int frozen);
int pear_unbox_fields(PearContext *context, const PearValue *value, const char *class_name,
                      size_t count, const char *const *names, PearScalar *fields);
PearValue *pear_operate(PearContext *context, PearOperator operation,
                        const PearValue *left, const PearValue *right);
PearScalar pear_operate_scalar(PearContext *context, PearOperator operation,
                               PearScalar left, PearScalar right);
/* Comparison and membership without allocating the Bool. */
PearScalar pear_test(PearContext *context, PearOperator operation,
                     const PearValue *left, const PearValue *right);
PearScalar pear_negate(PearContext *context, PearScalar value);
int pear_is_text(const PearValue *value, const char *data, size_t length);
int pear_is_scalar(const PearValue *value, PearScalar scalar);

/* Direct LLVM entries use pointers, not target-specific aggregate arguments. */
void pear_ir_unbox(PearContext *, const PearValue *, PearScalar *out);
void pear_ir_unbox_owned(PearContext *, PearValue *owned, PearScalar *out);
PearValue *pear_ir_box(const PearScalar *);
void pear_ir_operate_scalar(PearContext *, PearOperator, const PearScalar *, const PearScalar *, PearScalar *out);
void pear_ir_test(PearContext *, PearOperator, const PearValue *, const PearValue *, PearScalar *out);
void pear_ir_negate(PearContext *, const PearScalar *, PearScalar *out);
int pear_ir_is_scalar(const PearValue *, const PearScalar *);
const PearValue *pear_ir_index_at(PearContext *, const PearValue *, const PearScalar *);
void pear_ir_set_index_at(PearContext *, PearValue *, const PearScalar *, PearValue *owned);
PearValue *pear_ir_index_take_at(PearContext *, PearValue *, const PearScalar *);
void pear_ir_byte_at(PearContext *, const PearValue *, const PearScalar *, PearScalar *out);
void pear_ir_byte(PearContext *, const PearValue *, size_t, PearScalar *out);
int pear_ir_truth(PearContext *, const PearScalar *);
int64_t pear_ir_scalar_to_int(PearContext *, const PearScalar *);
uint64_t pear_ir_scalar_to_nat(PearContext *, const PearScalar *);

/* The checks before every compiled call: record cancellation, then return
 * whether the context may still run the callee. */
int pear_ready(PearContext *context);
/* Checked compiler entries. Arguments stay with the caller. A successful
 * call returns an owned value, including both arms of fallible operations. */
typedef enum PearJsonLookup {
    PEAR_JSON_FIELD, PEAR_JSON_ITEM, PEAR_JSON_ROOT, PEAR_JSON_NEXT, PEAR_JSON_KIND,
    PEAR_JSON_EMIT, PEAR_JSON_NUMBER, PEAR_JSON_BOOL, PEAR_JSON_STRING, PEAR_JSON_INT, PEAR_JSON_FLOAT
} PearJsonLookup;
PearValue *pear_json_lookup(PearContext *context, PearJsonLookup operation,
                            size_t count, PearValue *const *args);
typedef enum PearBuilderOp {
    PEAR_BUILDER_CREATE, PEAR_BUILDER_APPEND, PEAR_BUILDER_APPEND_BYTES,
    PEAR_BUILDER_TO_TEXT, PEAR_BUILDER_TO_BYTES, PEAR_BUILDER_DRAIN_BYTES
} PearBuilderOp;
PearValue *pear_builder_op(PearContext *context, PearBuilderOp operation,
                           size_t count, PearValue *const *args);
typedef enum PearDataOp {
    PEAR_DATA_GET, PEAR_DATA_PUT, PEAR_DATA_CONTAINS, PEAR_DATA_APPEND,
    PEAR_DATA_TEXT, PEAR_DATA_SLICE_BYTES, PEAR_DATA_PACKED_INT, PEAR_DATA_PACKED_NAT, PEAR_DATA_REMOVE
} PearDataOp;
PearValue *pear_data_op(PearContext *context, PearDataOp operation,
                        size_t count, PearValue *const *args);
#define PEAR_UI_OPS(X) \
    X(open,4) X(close,1) X(next,1) X(pass,1) X(enter,3) X(leave,1) X(slot,2) X(end_slot,1) \
    X(place,2) X(action,2) X(fired,2) X(fire,2) X(ran,1) X(restore,3) X(keep,3) X(key,3) \
    X(rows,4) X(reuse,3) X(column,5) X(row,5) X(stack,4) X(scroll,5) X(lazy_column,6) \
    X(spacer,3) X(divider,3) X(text,4) X(heading,5) X(status,4) X(progress,5) X(button,7) \
    X(input,9) X(checkbox,5) X(switch_control,5) X(slider,8) X(canvas,7) X(end_canvas,2) \
    X(rect,8) X(circle,6) X(line,7) X(paint_text,6) X(rgb,4) X(signal,1) X(tree,1) X(audit,1) \
    X(find,3) X(click,2) X(type_text,3) X(press_key,2) X(screenshot,2) X(root_required,0) X(read_signal,1) \
    X(end_row,1) X(gpu_draw,7) X(paint_vector,9) X(paint_image,8)
#define PEAR_UI_ENUM(name,count) PEAR_UI_OP_##name,
typedef enum { PEAR_UI_OPS(PEAR_UI_ENUM) PEAR_UI_OP_COUNT } PearUiOp;
#undef PEAR_UI_ENUM
/* Only keep consumes its third argument. The stack-scalar path cannot take ownership. */
PearValue *pear_ui_op(PearContext *context, PearUiOp op, size_t count, PearValue *const *args);
typedef struct { PearValue *value; PearScalar scalar; } PearUiArg;
PearValue *pear_ui_args(PearContext *context, PearUiOp op, size_t count, const PearUiArg *args);
/* Ask the JIT resolver for the direct entry of a compiled function. */
void *pear_resolve_direct(PearContext *context, const char *name);

const PearValue *pear_index_at(PearContext *context, const PearValue *value, PearScalar index);
void pear_set_index_at(PearContext *context, PearValue *value, PearScalar index, PearValue *owned);
PearValue *pear_index_take_at(PearContext *context, PearValue *value, PearScalar index);
/* The Nat that indexing a Bytes value gives, without building its item cache. */
PearScalar pear_byte_at(PearContext *context, const PearValue *value, PearScalar index);
/* position is a hint: the field name is verified and searched on a mismatch. */
const PearValue *pear_field_at(PearContext *context, const PearValue *value,
                               size_t position, const char *name);
/* Loop access by position. Results are borrowed until the container changes. */
const PearValue *pear_item(PearContext *context, const PearValue *value, size_t position);
const PearValue *pear_item_key(PearContext *context, const PearValue *map, size_t position);
PearScalar pear_byte(PearContext *context, const PearValue *bytes, size_t position);
/* Copy the character at a byte offset and advance the offset past it. */
PearValue *pear_character(PearContext *context, const PearValue *text, size_t *offset);
size_t pear_text_size(PearContext *context, const PearValue *text);
/* Share one more reference to a copyable value. The caller must only read it. */
PearValue *pear_share(PearContext *context, const PearValue *value);

static inline PearScalar pear_no_scalar(void) {
    PearScalar r; r.tag = PEAR_NO_SCALAR; r.frozen = 0; r.as.natural = 0; return r;
}
static inline PearScalar pear_omitted(void) {
    PearScalar r; r.tag = PEAR_OMITTED; r.frozen = 0; r.as.natural = 0; return r;
}
static inline PearScalar pear_scalar_unit(void) {
    PearScalar r; r.tag = PEAR_UNIT; r.frozen = 0; r.as.natural = 0; return r;
}
static inline PearScalar pear_scalar_bool(int value) {
    PearScalar r; r.tag = PEAR_BOOL; r.frozen = 0; r.as.natural = value != 0; return r;
}
static inline PearScalar pear_scalar_int(int64_t value) {
    PearScalar r; r.tag = PEAR_INT; r.frozen = 0; r.as.integer = value; return r;
}
static inline PearScalar pear_scalar_nat(uint64_t value) {
    PearScalar r; r.tag = PEAR_NAT; r.frozen = 0; r.as.natural = value; return r;
}
static inline PearScalar pear_scalar_float(double value) {
    PearScalar r; r.tag = PEAR_FLOAT; r.frozen = 0; r.as.floating = value; return r;
}
static inline int pear_truth(PearContext *context, PearScalar value) {
    if (value.tag == PEAR_BOOL) return value.as.natural != 0;
    pear_fail(context, "runtime type mismatch");
    return 0;
}
/* The conversions of pear_as_int and pear_as_nat. */
static inline int64_t pear_scalar_to_int(PearContext *context, PearScalar value) {
    if (value.tag == PEAR_INT || (value.tag == PEAR_NAT && value.as.integer >= 0)) return value.as.integer;
    pear_fail(context, "runtime type mismatch");
    return 0;
}
static inline uint64_t pear_scalar_to_nat(PearContext *context, PearScalar value) {
    if (value.tag == PEAR_NAT || (value.tag == PEAR_INT && value.as.integer >= 0)) return value.as.natural;
    pear_fail(context, "runtime type mismatch");
    return 0;
}
static inline PearScalar pear_scalar_negate(PearContext *context, PearScalar value) {
    if ((value.tag == PEAR_INT && value.as.integer != INT64_MIN) || (value.tag == PEAR_NAT && value.as.integer >= 0))
        return pear_scalar_int(-value.as.integer);
    return pear_negate(context, value);
}
/* Mixed Int and Nat arithmetic is signed when the Nat fits, as in pear_as_int. */
static inline int pear_signed_pair(PearScalar a, PearScalar b) {
    if (a.tag == PEAR_INT) return b.tag == PEAR_INT || (b.tag == PEAR_NAT && b.as.integer >= 0);
    return a.tag == PEAR_NAT && a.as.integer >= 0 && b.tag == PEAR_INT;
}
#define PEAR_SCALAR_ARITHMETIC(function, operation, builtin, symbol) \
    static inline PearScalar function(PearContext *context, PearScalar a, PearScalar b) { \
        if (a.tag == PEAR_NAT && b.tag == PEAR_NAT) { \
            unsigned long long r; \
            if (!__builtin_u##builtin##ll_overflow(a.as.natural, b.as.natural, &r)) return pear_scalar_nat(r); \
        } else if (pear_signed_pair(a, b)) { \
            long long r; \
            if (!__builtin_s##builtin##ll_overflow(a.as.integer, b.as.integer, &r)) return pear_scalar_int(r); \
        } else if (a.tag == PEAR_FLOAT && b.tag == PEAR_FLOAT) { \
            double r = a.as.floating symbol b.as.floating; \
            if (__builtin_isfinite(r)) return pear_scalar_float(r); \
        } \
        return pear_operate_scalar(context, operation, a, b); \
    }
PEAR_SCALAR_ARITHMETIC(pear_scalar_add, PEAR_ADD, add, +)
PEAR_SCALAR_ARITHMETIC(pear_scalar_subtract, PEAR_SUBTRACT, sub, -)
PEAR_SCALAR_ARITHMETIC(pear_scalar_multiply, PEAR_MULTIPLY, mul, *)
#undef PEAR_SCALAR_ARITHMETIC
#define PEAR_SCALAR_DIVISION(function, operation, symbol) \
    static inline PearScalar function(PearContext *context, PearScalar a, PearScalar b) { \
        if (a.tag == PEAR_NAT && b.tag == PEAR_NAT) { \
            if (b.as.natural) return pear_scalar_nat(a.as.natural symbol b.as.natural); \
        } else if (pear_signed_pair(a, b) && b.as.integer && !(a.as.integer == INT64_MIN && b.as.integer == -1)) \
            return pear_scalar_int(a.as.integer symbol b.as.integer); \
        return pear_operate_scalar(context, operation, a, b); \
    }
PEAR_SCALAR_DIVISION(pear_scalar_divide, PEAR_DIVIDE, /)
PEAR_SCALAR_DIVISION(pear_scalar_remainder, PEAR_REMAINDER, %)
#undef PEAR_SCALAR_DIVISION
/* Unordered floats take the shared path: ordering fails and equality is false. */
#define PEAR_SCALAR_COMPARISON(function, operation, symbol) \
    static inline PearScalar function(PearContext *context, PearScalar a, PearScalar b) { \
        if (a.tag == PEAR_NAT && b.tag == PEAR_NAT) return pear_scalar_bool(a.as.natural symbol b.as.natural); \
        if (pear_signed_pair(a, b)) return pear_scalar_bool(a.as.integer symbol b.as.integer); \
        if (a.tag == PEAR_FLOAT && b.tag == PEAR_FLOAT && !__builtin_isunordered(a.as.floating, b.as.floating)) \
            return pear_scalar_bool(a.as.floating symbol b.as.floating); \
        return pear_operate_scalar(context, operation, a, b); \
    }
PEAR_SCALAR_COMPARISON(pear_scalar_equal, PEAR_EQUAL, ==)
PEAR_SCALAR_COMPARISON(pear_scalar_not_equal, PEAR_NOT_EQUAL, !=)
PEAR_SCALAR_COMPARISON(pear_scalar_less, PEAR_LESS, <)
PEAR_SCALAR_COMPARISON(pear_scalar_less_equal, PEAR_LESS_EQUAL, <=)
PEAR_SCALAR_COMPARISON(pear_scalar_greater, PEAR_GREATER, >)
PEAR_SCALAR_COMPARISON(pear_scalar_greater_equal, PEAR_GREATER_EQUAL, >=)
#undef PEAR_SCALAR_COMPARISON

#ifdef __cplusplus
}
#endif
#endif
