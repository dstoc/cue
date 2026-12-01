/* Synthetic GTK windows for tests/stashed_floats.py. */
#include <gtk/gtk.h>
#include <glib-unix.h>
#include <signal.h>
#include <stdio.h>

static gboolean key_pressed(GtkWidget *window, GdkEventKey *event, gpointer unused) {
    (void)unused;
    printf("%s %s\n", gtk_window_get_title(GTK_WINDOW(window)), gdk_keyval_name(event->keyval));
    fflush(stdout);
    return FALSE;
}

static GtkWindow *window_with_title(const char *title) {
    GtkWindow *window = GTK_WINDOW(gtk_window_new(GTK_WINDOW_TOPLEVEL));
    gtk_window_set_title(window, title);
    gtk_window_set_default_size(window, 260, 160);
    g_signal_connect(window, "key-press-event", G_CALLBACK(key_pressed), NULL);
    return window;
}

struct family {
    GtkWindow *parent;
    const char *title;
};

static gboolean show_modal(gpointer data) {
    struct family *family = data;
    GtkWindow *dialog = window_with_title(family->title);
    gtk_window_set_transient_for(dialog, family->parent);
    gtk_window_set_modal(dialog, TRUE);
    gtk_window_set_type_hint(dialog, GDK_WINDOW_TYPE_HINT_DIALOG);
    gtk_widget_show(GTK_WIDGET(dialog));
    return G_SOURCE_REMOVE;
}

int main(int argc, char **argv) {
    gtk_init(&argc, &argv);
    if (argc != 2 && argc != 3) return 2;
    GtkWindow *parent = window_with_title(argv[1]);
    struct family family = {parent, argv[2]};
    if (argc == 3) g_unix_signal_add(SIGUSR1, show_modal, &family);
    gtk_widget_show(GTK_WIDGET(parent));
    gtk_main();
    return 0;
}
