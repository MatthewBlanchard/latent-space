#include <webkit2/webkit2.h>
#include <string.h>

// The SDK is served from the same embedded archive as the browser viewer.
static gboolean save_sdk(WebKitDownload *download, const gchar *name, gpointer window) {
    (void)name;
    GtkWidget *picker = gtk_file_chooser_dialog_new("Save Latent Space SDK", GTK_WINDOW(window),
        GTK_FILE_CHOOSER_ACTION_SAVE, "_Cancel", GTK_RESPONSE_CANCEL, "_Save", GTK_RESPONSE_ACCEPT, NULL);
    gtk_file_chooser_set_current_name(GTK_FILE_CHOOSER(picker), "latent-space-sdk.zip");
    gtk_file_chooser_set_do_overwrite_confirmation(GTK_FILE_CHOOSER(picker), TRUE);
    if (gtk_dialog_run(GTK_DIALOG(picker)) == GTK_RESPONSE_ACCEPT) {
        gchar *uri = gtk_file_chooser_get_uri(GTK_FILE_CHOOSER(picker));
        webkit_download_set_allow_overwrite(download, TRUE);
        webkit_download_set_destination(download, uri);
        g_free(uri);
    } else webkit_download_cancel(download);
    gtk_widget_destroy(picker);
    return TRUE;
}

static void download_started(WebKitWebContext *context, WebKitDownload *download, gpointer window) {
    (void)context;
    g_signal_connect(download, "decide-destination", G_CALLBACK(save_sdk), window);
}

static gboolean restrict_navigation(WebKitWebView *view, WebKitPolicyDecision *decision,
                                    WebKitPolicyDecisionType type, gpointer url) {
    (void)view;
    if (type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION || type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION) {
        WebKitNavigationAction *action = webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
        const char *dest = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
        if (!g_str_has_prefix(dest, url)) {
            webkit_policy_decision_ignore(decision);
            return TRUE;
        }
    }
    return FALSE;
}

int latent_window(const char *url) {
    if (!gtk_init_check(NULL, NULL)) return 1;
    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(window), "Latent Space");
    gtk_window_set_default_size(GTK_WINDOW(window), 1280, 800);
    WebKitWebView *view = WEBKIT_WEB_VIEW(webkit_web_view_new());
    g_signal_connect(webkit_web_view_get_context(view), "download-started", G_CALLBACK(download_started), window);
    // Restrict navigation to the client origin, including SDK downloads.
    const char *path = strchr(url + strlen("http://"), '/');
    g_autofree char *origin = g_strndup(url, path - url + 1);
    g_signal_connect(view, "decide-policy", G_CALLBACK(restrict_navigation), origin);
    g_signal_connect(window, "destroy", G_CALLBACK(gtk_main_quit), NULL);
    gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));
    webkit_web_view_load_uri(view, url);
    gtk_widget_show_all(window);
    gtk_main();
    return 0;
}
