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
static unsigned progress;
static int timed_owner(PearContext *c, void *storage, size_t count, PearValue *const *args, PearValue **out) {
    assert(count == 2);
    uint64_t *saved = storage;
    PearValue *status = NULL;
    if (!saved[0]) {
        if (!pear_poll_builtin(c, "std.concurrency.acquire", 1, args, &status)) return 0;
        assert(pear_result_is_ok(c, status)); pear_drop(c, status);
        saved[0] = UINT64_C(4294967296);
        saved[1] = ++progress;
    }
    if (!pear_poll_builtin(c, "std.temporal.sleep", 1, args + 1, &status)) return 0;
    assert(pear_result_is_ok(c, status)); pear_drop(c, status);
    assert(pear_poll_builtin(c, "std.concurrency.release", 1, args, &status));
    assert(pear_result_is_ok(c, status)); pear_drop(c, status);
    *out = pear_nat(saved[0] + saved[1] + progress);
    return 1;
}
static int read_peer(PearContext *c, void *storage, size_t count, PearValue *const *args, PearValue **out) {
    (void)storage;
    assert(progress == 1);
    ++progress;
    return pear_poll_effect_call(c, "std.files.Files", "read", count, args, out);
}
static int sleep_task(PearContext *c, void *storage, size_t count, PearValue *const *args, PearValue **out) {
    (void)storage;
    return pear_poll_builtin(c, "std.temporal.sleep", count, args, out);
}
static void tasks(PearContext *c) {
    PearFrame *frame = pear_frame_new(c);
    #define OWN(value) pear_frame_track(frame, (value))
    pear_register(c, "timed", NULL, "rr");
    pear_register_async(c, "timed", 2 * sizeof(uint64_t), timed_owner, NULL);
    pear_register(c, "reader", NULL, "r");
    pear_register_async(c, "reader", 0, read_peer, NULL);
    PearValue *path = OWN(pear_string("record.json", 11));
    PearValue *replay = OWN(pear_builtin(c, "Replay", 1, &path));
    assert(replay);
    PearProviderScope *provider = pear_provide(c, "std.files.Files", replay);
    PearValue *lock = OWN(pear_result_take(c, OWN(pear_builtin(c, "std.concurrency.lock", 0, NULL))));
    PearValue *args[] = {lock, OWN(pear_nat(10))};
    PearValue *key = OWN(pear_string("key", 3));
    PearTaskGroup *group = pear_scope_enter(c);
    PearValue *first = OWN(pear_async(c, group, "timed", 2, args));
    PearValue *second = OWN(pear_async(c, group, "timed", 2, args));
    PearValue *read = OWN(pear_async(c, group, "reader", 1, &key));
    /* A sleep in the script must drive ready jobs even before the first await. */
    PearValue *tick = OWN(pear_nat(1));
    for (unsigned attempts = 0; progress < 2 && attempts < 100; ++attempts) {
        PearValue *status = pear_builtin(c, "std.temporal.sleep", 1, &tick);
        assert(pear_result_is_ok(c, status));
        pear_drop(c, status);
    }
    assert(progress >= 2);
    /* The reader runs while the first timer holds the lock. The second
     * timer cannot start until that owner wakes and releases the lock. */
    assert(pear_as_nat(c, OWN(pear_await_take(c, first))) == UINT64_C(4294967299));
    assert(pear_as_nat(c, OWN(pear_await_take(c, second))) == UINT64_C(4294967302));
    PearValue *result = OWN(pear_await(c, read));
    assert(pear_result_is_ok(c, result));
    assert(!strcmp(pear_as_string(c, pear_result_value(c, result), NULL), "saved"));
    assert(pear_result_is_ok(c, OWN(pear_scope_leave(c, group))));
    pear_end_provide(c, provider);

    /* A short timer must overtake older waits. Cancellation must remove
     * every other deadline before releasing the discarded jobs. */
    pear_register(c, "sleep", NULL, "r");
    pear_register_async(c, "sleep", 0, sleep_task, NULL);
    group = pear_scope_enter(c);
    for (unsigned i = 0; i < 32; ++i) {
        PearValue *duration = OWN(pear_nat(60000 + (i * 17) % 32));
        PearValue *job = pear_async(c, group, "sleep", 1, &duration);
        assert(job);
        pear_drop(c, job);
    }
    PearValue *short_timer = OWN(pear_async(c, group, "sleep", 1, &tick));
    assert(pear_result_is_ok(c, OWN(pear_await_take(c, short_timer))));
    pear_scope_fail(c, group, pear_result(0, pear_nat(88)));
    result = OWN(pear_scope_leave(c, group));
    assert(!pear_result_is_ok(c, result) && pear_as_nat(c, pear_result_value(c, result)) == 88);
    assert(!pear_context_failed(c));
    pear_frame_free(frame);
    #undef OWN
}
static void prelude(PearContext *context) {
    PearFrame *frame = pear_frame_new(context);
    #define OWN(value) pear_frame_track(frame, (value))
    #define STR(value) OWN(pear_string(value, strlen(value)))
    #define CALL(name, ...) OWN(pear_builtin(context, name, sizeof((PearValue *[]){__VA_ARGS__}) / sizeof(PearValue *), (PearValue *[]){__VA_ARGS__}))
    PearValue *result = CALL("pear.runtime.convert.parse_int", STR("-9223372036854775808"));
    assert(pear_result_is_ok(context, result) && pear_as_int(context, pear_result_value(context, result)) == INT64_MIN);
    result = CALL("pear.runtime.convert.parse_nat", STR("18446744073709551615"));
    assert(pear_result_is_ok(context, result) && pear_as_nat(context, pear_result_value(context, result)) == UINT64_MAX);
    result = CALL("pear.runtime.convert.nat_to_int", OWN(pear_nat(UINT64_MAX)));
    assert(!pear_result_is_ok(context, result));
    result = CALL("pear.runtime.convert.parse_nat", STR("+1"));
    assert(!pear_result_is_ok(context, result));
    result = CALL("pear.runtime.convert.int_to_string", OWN(pear_int(INT64_MIN)));
    assert(!strcmp(pear_as_string(context, result, NULL), "-9223372036854775808"));
    result = CALL("pear.runtime.convert.nat_to_string", OWN(pear_nat(UINT64_MAX)));
    assert(!strcmp(pear_as_string(context, result, NULL), "18446744073709551615"));
    result = CALL("pear.runtime.convert.int_to_nat", OWN(pear_int(42)));
    assert(pear_result_is_ok(context, result) && pear_as_nat(context, pear_result_value(context, result)) == 42);
    assert(pear_as_bool(context, CALL("pear.runtime.string.starts_with", STR("épear🍐"), STR("é"))));
    assert(pear_as_bool(context, CALL("pear.runtime.string.ends_with", STR("épear🍐"), STR("🍐"))));
    assert(pear_as_bool(context, OWN(pear_binary(context, "in", STR("ear"), STR("pear🍐")))));
    result = CALL("pear.runtime.string.trim", STR(" \tÉ PEAR🍐\n"));
    result = CALL("pear.runtime.string.ascii_lowercase", result);
    assert(!strcmp(pear_as_string(context, result, NULL), "É pear🍐"));
    result = CALL("pear.runtime.string.ascii_uppercase", STR("é pear🍐"));
    assert(!strcmp(pear_as_string(context, result, NULL), "é PEAR🍐"));
    result = CALL("pear.runtime.string.split", STR("é,🍐,"), STR(","));
    assert(pear_result_is_ok(context, result) && pear_length(context, pear_result_value(context, result)) == 3);
    result = CALL("pear.runtime.string.split", STR("pear"), STR(""));
    assert(!pear_result_is_ok(context, result));
    result = CALL("pear.runtime.string.repeated", STR("é"), OWN(pear_nat(2)));
    assert(pear_result_is_ok(context, result) && !strcmp(pear_as_string(context, pear_result_value(context, result), NULL), "éé"));
    result = CALL("pear.runtime.string.repeated", STR("x"), OWN(pear_nat(UINT64_MAX)));
    assert(!pear_result_is_ok(context, result));
    result = CALL("std.regex.compile", STR("fruit-(🍐|é)\\d+$"));
    assert(pear_result_is_ok(context, result));
    PearValue *rule = OWN(pear_result_take(context, result));
    assert(pear_as_bool(context, CALL("std.regex.is_match", rule, STR("ripe fruit-🍐42"))));
    result = CALL("std.regex.captures", rule, STR("ripe fruit-🍐42"));
    assert(pear_result_is_ok(context, result));
    const PearValue *part = pear_index(context, pear_result_value(context, result), OWN(pear_nat(1)));
    assert(!strcmp(pear_as_string(context, pear_field(context, part, "text"), NULL), "🍐"));
    assert(!pear_as_bool(context, CALL("std.regex.is_match", rule, STR("fruit-é42x"))));
    assert(!pear_result_is_ok(context, CALL("std.regex.compile", STR("[z-a]"))));
    assert(!pear_context_failed(context)); pear_frame_free(frame);
    #undef OWN
    #undef STR
    #undef CALL
}
static void calendar_values(PearContext *context) {
    PearFrame *frame = pear_frame_new(context);
    #define OWN(value) pear_frame_track(frame, (value))
    #define NUM(value) OWN(pear_int(value))
    #define STR(value) OWN(pear_string(value, strlen(value)))
    #define CALL(name, ...) OWN(pear_builtin(context, name, sizeof((PearValue *[]){__VA_ARGS__}) / sizeof(PearValue *), (PearValue *[]){__VA_ARGS__}))
    PearValue *result = CALL("std.temporal.from_parts", NUM(0), NUM(1), NUM(1), NUM(0), NUM(0), NUM(0), NUM(0));
    assert(pear_result_is_ok(context, result) && pear_as_int(context, pear_result_value(context, result)) == INT64_C(-62167219200000));
    result = CALL("std.temporal.from_parts", NUM(9999), NUM(12), NUM(31), NUM(23), NUM(59), NUM(59), NUM(999));
    assert(pear_result_is_ok(context, result) && pear_as_int(context, pear_result_value(context, result)) == INT64_C(253402300799999));
    result = CALL("std.temporal.parts", NUM(-1));
    assert(pear_result_is_ok(context, result));
    const PearValue *parts = pear_result_value(context, result);
    const int64_t expected[] = {1969, 12, 31, 23, 59, 59, 999};
    assert(pear_length(context, parts) == 7);
    for (size_t i = 0; i < 7; ++i)
        assert(pear_as_int(context, pear_index(context, parts, OWN(pear_nat(i)))) == expected[i]);
    result = CALL("std.temporal.from_parts", NUM(1900), NUM(2), NUM(29), NUM(0), NUM(0), NUM(0), NUM(0));
    assert(!pear_result_is_ok(context, result));
    result = CALL("std.temporal.parse", STR("0000-02-29T00:00:00Z"));
    assert(pear_result_is_ok(context, result));
    result = CALL("std.temporal.format", (PearValue *)pear_result_value(context, result));
    assert(pear_result_is_ok(context, result));
    assert(!strcmp(pear_as_string(context, pear_result_value(context, result), NULL), "0000-02-29T00:00:00.000Z"));
    result = CALL("std.temporal.parts", NUM(INT64_MAX));
    assert(!pear_result_is_ok(context, result));
    result = CALL("std.temporal.format", NUM(INT64_MIN));
    assert(!pear_result_is_ok(context, result));
    assert(!pear_context_failed(context)); pear_frame_free(frame);
    #undef OWN
    #undef NUM
    #undef STR
    #undef CALL
}
int main(void) {
    PearContext *context = pear_context_new();
    prelude(context);
    calendar_values(context);
    tasks(context);
    PearValue *text = pear_string("pear", 4), *number = pear_nat(4);
    PearValue *args[] = {text, number};
    PearValue *empty = pear_sequence(context, PEAR_LIST, 0, NULL);
    capability(context, "std.process.run", 3, (PearValue *[]){text, empty, number});
    capability(context, "std.terminal.size", 0, NULL);
    capability(context, "std.terminal.read_key", 0, NULL);
    capability(context, "std.desktop.open", 3, (PearValue *[]){text, number, number});
    pear_drop(context, empty);
    capability(context, "std.files.read", 1, args);
    capability(context, "std.net.get", 1, args);
    capability(context, "std.net.tcp_connect", 2, args);
    capability(context, "std.net.tcp_listen", 2, args);
    capability(context, "std.net.tcp_accept", 1, args);
    capability(context, "std.net.tcp_local_port", 1, args);
    PearValue *callback = pear_function(context, "reader", 1, (PearValue *[]){pear_clone(context, text)});
    PearValue *thread = pear_builtin(context, "std.concurrency.thread", 1, &callback);
    assert(thread && !pear_result_is_ok(context, thread));
    const PearValue *message = pear_field(context, pear_result_value(context, thread), "message");
    assert(!strcmp(pear_as_string(context, message, NULL), "capability unavailable: WebAssembly concurrency"));
    pear_drop(context, thread);
    pear_drop(context, callback);
    capability(context, "std.crypto.random_bytes", 1, &number);
    PearValue *bytes = pear_bytes((const unsigned char *)"abc", 3);
    capability(context, "std.native.call", 3, (PearValue *[]){text, text, bytes});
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
    puts("runtime wasm: arithmetic, prelude, calendar, typed effects, timer overlap, Replay, locks, joins and OS capability failures passed");
    return 0;
}
