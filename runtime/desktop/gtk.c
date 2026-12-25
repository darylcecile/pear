#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "window.h"
#include <gtk/gtk.h>
#include <unistd.h>

static void destroyed(GtkWidget *widget, gpointer data) {
    (void)widget;
    PearWindow *w = data;
    w->closed = 1;
    w->native = NULL;
}

static void changed(GtkWidget *widget, gpointer data) {
    PearControl *control = data;
    switch (control->kind) {
        case UI_TEXT: pear_window_emit(control, gtk_entry_get_text(GTK_ENTRY(widget)), 0); break;
        case UI_CHECK: pear_window_emit(control, "", gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(widget))); break;
        case UI_SLIDER: pear_window_emit(control, "", (int)gtk_range_get_value(GTK_RANGE(widget))); break;
        case UI_DROPDOWN: {
            int index = gtk_combo_box_get_active(GTK_COMBO_BOX(widget));
            if (index >= 0) pear_window_emit(control, "", index);
            break;
        }
        default: pear_window_emit(control, "", 0);
    }
}

int pear_window_open(PearWindow *w, const char *title, int width, int height) {
    if (gettid() != getpid() || !gtk_init_check(NULL, NULL)) return 0;
    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    w->native = window;
    g_signal_connect(window, "destroy", G_CALLBACK(destroyed), w);
    gtk_window_set_title(GTK_WINDOW(window), title);
    gtk_window_set_default_size(GTK_WINDOW(window), width, height);
    w->controls[0]->widget = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_container_add(GTK_CONTAINER(window), w->controls[0]->widget);
    return 1;
}

void pear_window_add(PearControl *parent, PearControl *c, const char *text, const char **items) {
    GtkWidget *widget = NULL;
    const char *signal = NULL;
    switch (c->kind) {
        case UI_COLUMN:
        case UI_ROW:
            widget = gtk_box_new(c->kind == UI_ROW ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL, c->first);
            break;
        case UI_GRID:
            widget = gtk_grid_new();
            gtk_grid_set_row_spacing(GTK_GRID(widget), c->first);
            gtk_grid_set_column_spacing(GTK_GRID(widget), c->first);
            break;
        case UI_SCROLL:
            widget = gtk_scrolled_window_new(NULL, NULL);
            gtk_widget_set_hexpand(widget, TRUE);
            gtk_widget_set_vexpand(widget, TRUE);
            break;
        case UI_LABEL:
            widget = gtk_label_new(text);
            gtk_label_set_xalign(GTK_LABEL(widget), 0);
            break;
        case UI_BUTTON:
            widget = gtk_button_new_with_label(text);
            signal = "clicked";
            break;
        case UI_TEXT:
            widget = gtk_entry_new();
            gtk_entry_set_text(GTK_ENTRY(widget), text);
            signal = "changed";
            break;
        case UI_CHECK:
            widget = gtk_check_button_new_with_label(text);
            gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(widget), c->value);
            signal = "toggled";
            break;
        case UI_SLIDER:
            widget = gtk_scale_new_with_range(GTK_ORIENTATION_HORIZONTAL, c->first, c->second, 1);
            gtk_range_set_value(GTK_RANGE(widget), c->value);
            gtk_widget_set_hexpand(widget, TRUE);
            signal = "value-changed";
            break;
        case UI_DROPDOWN:
            widget = gtk_combo_box_text_new();
            for (int i = 0; i < c->first; i++) gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(widget), items[i]);
            gtk_combo_box_set_active(GTK_COMBO_BOX(widget), c->value);
            signal = "changed";
            break;
    }
    c->widget = widget;
    if (signal) g_signal_connect(widget, signal, G_CALLBACK(changed), c);
    if (c->kind <= UI_GRID) gtk_container_set_border_width(GTK_CONTAINER(widget), c->second);
    if (parent->kind == UI_GRID) {
        gtk_grid_attach(GTK_GRID(parent->widget), widget, parent->children % parent->value,
                        parent->children / parent->value, 1, 1);
    } else {
        gtk_container_add(GTK_CONTAINER(parent->widget), widget);
    }
    gtk_widget_show_all(widget);
}

void pear_window_set_text(PearControl *c, const char *text) {
    if (c->kind == UI_LABEL) gtk_label_set_text(GTK_LABEL(c->widget), text);
    else if (c->kind == UI_TEXT) gtk_entry_set_text(GTK_ENTRY(c->widget), text);
    else gtk_button_set_label(GTK_BUTTON(c->widget), text);
}

void pear_window_set_value(PearControl *c, int value) {
    if (c->kind == UI_CHECK) gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(c->widget), value);
    else if (c->kind == UI_SLIDER) gtk_range_set_value(GTK_RANGE(c->widget), value);
    else gtk_combo_box_set_active(GTK_COMBO_BOX(c->widget), value);
}

void pear_window_wait(PearWindow *w) {
    if (!gtk_widget_get_visible(w->native)) gtk_widget_show_all(w->native);
    while (!w->closed && !w->failed && !w->head) gtk_main_iteration_do(TRUE);
}

void pear_window_destroy(PearWindow *w) {
    gtk_widget_destroy(w->native);
}
