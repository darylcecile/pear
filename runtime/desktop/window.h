#ifndef PEAR_WINDOW_H
#define PEAR_WINDOW_H

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef enum {
    UI_COLUMN, UI_ROW, UI_GRID, UI_SCROLL, UI_LABEL, UI_BUTTON, UI_TEXT, UI_CHECK, UI_SLIDER, UI_DROPDOWN
} PearControlKind;

typedef struct PearWindow PearWindow;
typedef struct {
    PearWindow *window;
    size_t id, children;
    PearControlKind kind;
    int first, second, value;
    void *widget;
} PearControl;

typedef struct PearInput {
    size_t control;
    int value;
    struct PearInput *next;
    char text[];
} PearInput;

struct PearWindow {
    void *native;
    PearControl **controls;
    size_t count, capacity;
    int closed, updating, failed;
    PearInput *head, *tail;
    PearWindow *next;
};

// Copy event data while the toolkit still owns the text. Native callbacks never enter Pear.
static inline void pear_window_emit(PearControl *control, const char *text, int value) {
    PearWindow *w = control->window;
    if (w->closed || w->updating || w->failed) return;
    size_t length = strlen(text);
    PearInput *event = malloc(sizeof(*event) + length + 1);
    if (!event) { w->failed = 1; return; }
    event->control = control->id;
    event->value = value;
    event->next = NULL;
    memcpy(event->text, text, length + 1);
    if (w->tail) w->tail->next = event;
    else w->head = event;
    w->tail = event;
}

int pear_window_open(PearWindow *w, const char *title, int width, int height);
void pear_window_add(PearControl *parent, PearControl *control, const char *text, const char **items);
void pear_window_set_text(PearControl *control, const char *text);
void pear_window_set_value(PearControl *control, int value);
void pear_window_wait(PearWindow *w);
void pear_window_destroy(PearWindow *w);

static inline void pear_window_free(PearWindow *w) {
    w->closed = 1;
    if (w->native) pear_window_destroy(w);
    while (w->head) {
        PearInput *next = w->head->next;
        free(w->head);
        w->head = next;
    }
    for (size_t i = 0; i < w->count; i++) free(w->controls[i]);
    free(w->controls);
    free(w);
}
#endif
