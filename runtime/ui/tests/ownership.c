// Link with pear_runtime.c (-DPEAR_UI) and the native UI host.
#include "../../pear_runtime.h"
#include "../../pear_scalar.h"
#include <assert.h>
#include <pthread.h>
#include <string.h>

static int dropped;
static void destroy(PearContext *c, PearValue *self) {
    (void)c;
    (void)self;
    ++dropped;
}

static PearValue *open_headless(PearContext *c) {
    PearValue *args[] = {pear_string("UI", 2), pear_nat(64), pear_nat(64), pear_bool(1)};
    PearValue *result = pear_ui_op(c, PEAR_UI_OP_open, 4, args);
    for (size_t i = 0; i < 4; ++i) pear_drop(c, args[i]);
    assert(pear_result_is_ok(c, result));
    PearValue *window = pear_result_take(c, result);
    pear_drop(c, result);
    return window;
}

static int pass(PearContext *c, PearValue *window) {
    PearValue *result = pear_ui_op(c, PEAR_UI_OP_pass, 1, &window);
    int value = pear_as_bool(c, result);
    pear_drop(c, result);
    return value;
}

static void state_lifetime(int trap) {
    PearContext *c = pear_context_new();
    PearValue *window = open_headless(c);
    PearValue *args[] = {window, pear_nat(3), pear_object(c, "Owner", 0, NULL, NULL, destroy)};
    dropped = 0;
    assert(pass(c, window));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_restore, 3, args));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_keep, 3, args));
    assert(!pass(c, window));
    assert(!pear_context_failed(c) && dropped == 0);
    if (trap) {
        pear_fail(c, "stop");
    } else {
        assert(pass(c, window));
        args[2] = pear_object(c, "Owner", 0, NULL, NULL, destroy);
        pear_drop(c, pear_ui_op(c, PEAR_UI_OP_restore, 3, args));
        assert(dropped == 1);
        pear_drop(c, pear_ui_op(c, PEAR_UI_OP_keep, 3, args));
        pear_drop(c, pear_ui_op(c, PEAR_UI_OP_close, 1, &window));
        assert(dropped == 2);
        assert(!pear_ui_op(c, PEAR_UI_OP_next, 1, &window));
        assert(strstr(pear_context_error(c), "closed"));
    }
    pear_drop(c, args[1]);
    pear_drop(c, window);
    pear_context_free(c);
    assert(dropped == (trap ? 1 : 2));
}

static void row_lifetime(void) {
    PearContext *c = pear_context_new();
    PearValue *window = open_headless(c);
    PearValue *row[] = {window, pear_nat(1), pear_nat(10)};
    PearValue *state[] = {window, pear_nat(2), pear_object(c, "Owner", 0, NULL, NULL, destroy)};
    dropped = 0;
    assert(pass(c, window));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_enter, 3, row));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_restore, 3, state));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_keep, 3, state));
    pear_drop(c, pear_ui_op(c, PEAR_UI_OP_leave, 1, row));
    assert(!pass(c, window) && dropped == 0);
    assert(pass(c, window));
    assert(!pass(c, window) && dropped == 1);
    assert(!pear_context_failed(c));
    pear_drop(c, row[1]);
    pear_drop(c, row[2]);
    pear_drop(c, state[1]);
    pear_drop(c, window);
    pear_context_free(c);
    assert(dropped == 1);
}

static void action_lifetime(int foreign) {
    PearContext *c = pear_context_new();
    PearValue *first = open_headless(c);
    PearValue *second = foreign ? open_headless(c) : first;
    assert(pass(c, first));
    PearValue *args[] = {first, pear_nat(1)};
    PearValue *action = pear_ui_op(c, PEAR_UI_OP_action, 2, args);
    pear_drop(c, args[1]);
    assert(!pass(c, first));
    assert(pass(c, second));
    PearValue *check[] = {second, action};
    assert(!pear_ui_op(c, PEAR_UI_OP_fired, 2, check));
    assert(strstr(pear_context_error(c), "stale or foreign"));
    pear_drop(c, action);
    if (foreign) pear_drop(c, second);
    pear_drop(c, first);
    pear_context_free(c);
}

typedef struct { PearContext *context; PearValue *window; } Worker;
static void *off_thread(void *pointer) {
    Worker *worker = pointer;
    assert(!pear_ui_op(worker->context, PEAR_UI_OP_next, 1, &worker->window));
    pear_drop(worker->context, worker->window);
    return NULL;
}

static void worker_release(void) {
    PearContext *c = pear_context_new();
    Worker worker = {c, open_headless(c)};
    pthread_t thread;
    assert(!pthread_create(&thread, NULL, off_thread, &worker));
    assert(!pthread_join(thread, NULL));
    assert(strstr(pear_context_error(c), "main task"));
    pear_context_free(c);
}

static void ordered_remove(void) {
    PearContext *c = pear_context_new();
    dropped = 0;
    PearValue *items[] = {pear_nat(1), pear_object(c, "Owner", 0, NULL, NULL, destroy), pear_nat(3)};
    PearValue *args[] = {pear_sequence_owned(c, PEAR_LIST, 3, items), pear_nat(1)};
    pear_drop(c, pear_data_op(c, PEAR_DATA_REMOVE, 2, args));
    assert(dropped == 1 && pear_length(c, args[0]) == 2);
    assert(pear_as_nat(c, pear_index(c, args[0], args[1])) == 3);
    pear_drop(c, args[1]);
    args[1] = pear_nat(2);
    assert(!pear_data_op(c, PEAR_DATA_REMOVE, 2, args));
    assert(strstr(pear_context_error(c), "out of bounds"));
    pear_drop(c, args[1]);
    pear_drop(c, args[0]);
    pear_context_free(c);
    assert(dropped == 1);
}

void runtime_ui_ownership(void) {
    state_lifetime(0);
    state_lifetime(1);
    row_lifetime();
    action_lifetime(0);
    action_lifetime(1);
    worker_release();
    ordered_remove();
}

#ifndef PEAR_UI_RUNTIME_TEST
int main(void) {
    runtime_ui_ownership();
}
#endif
