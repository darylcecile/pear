#include "../pear_runtime.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

static void capability(PearContext *context, const char *name, size_t count, PearValue **args) {
    PearValue *result = pear_builtin(context, name, count, args);
    assert(result && !pear_result_is_ok(context, result));
    const PearValue *error = pear_result_value(context, result);
    const PearValue *message = pear_field(context, error, "message");
    assert(strstr(pear_as_string(context, message, NULL), "capability unavailable"));
    pear_drop(context, result);
}
static PearValue *provided_number(PearContext *context, size_t count, PearValue *const *args) {
    (void)context; (void)args; assert(count == 1); return pear_nat(42);
}
int main(void) {
    PearContext *context = pear_context_new();
    PearValue *text = pear_string("pear", 4), *number = pear_nat(4);
    PearValue *args[] = {text, number};
    capability(context, "std.files.read", 1, args);
    capability(context, "std.net.get", 1, args);
    capability(context, "std.net.tcp_connect", 2, args);
    capability(context, "std.concurrency.lock", 0, NULL);
    capability(context, "std.crypto.random_bytes", 1, &number);
    PearValue *bytes = pear_bytes((const unsigned char *)"abc", 3);
    capability(context, "std.crypto.sha256", 1, &bytes);
    PearValue *value = pear_int(8), *other = pear_int(3);
    PearValue *result = pear_binary(context, "**", value, other);
    assert(pear_as_int(context, result) == 512); pear_drop(context, result);
    PearValue *replacement = pear_string("ripe", 4);
    PearValue *replace_args[] = {text, text, replacement};
    result = pear_builtin(context, "String.replace", 3, replace_args);
    assert(!strcmp(pear_as_string(context, result, NULL), "ripe")); pear_drop(context, result);
    assert(!pear_context_failed(context));
    pear_record_begin(context, "not-created");
    assert(pear_context_failed(context));
    assert(strstr(pear_context_error(context), "capability unavailable"));
    pear_drop(context, replacement); pear_drop(context, text); pear_drop(context, number);
    pear_drop(context, bytes); pear_drop(context, value); pear_drop(context, other);
    pear_context_free(context);
    context = pear_context_new();
    pear_register(context, "Numbers.get", provided_number, "r");
    PearValue *provider = pear_object(context, "Numbers", 0, NULL, NULL, NULL);
    PearProviderScope *scope = pear_provide(context, "Number", provider);
    const PearType nat_type = {.kind = PEAR_TYPE_NAT}, string_type = {.kind = PEAR_TYPE_STRING};
    result = pear_effect_call_typed(context, "Number", "get", 0, NULL, &nat_type);
    assert(result && pear_as_nat(context, result) == 42); pear_drop(context, result);
    assert(!pear_effect_call_typed(context, "Number", "get", 0, NULL, &string_type));
    assert(pear_context_failed(context));
    assert(strstr(pear_context_error(context), "declared type"));
    pear_end_provide(context, scope); pear_drop(context, provider); pear_context_free(context);
    puts("runtime wasm: arithmetic, typed effect boundaries, and explicit OS capability failures passed");
    return 0;
}
