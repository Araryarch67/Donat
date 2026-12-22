package dev.donat;

import android.app.NativeActivity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;

/** Donat's window. NativeActivity alone drops the photos other apps send while Donat is open. */
public final class Main extends NativeActivity {
    private static volatile Uri view;

    @Override
    protected void onCreate(Bundle state) {
        if (state == null) {
            take(getIntent());
        }
        super.onCreate(state);
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        setIntent(i);
        take(i);
    }

    private static void take(Intent i) {
        // Reopened from Recents: Android repeats the old intent, which was already shown.
        if (i != null && i.getData() != null && (i.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0) {
            view = i.getData();
        }
    }

    /** The photo or video another app asked Donat to show, once; null when there is none. */
    public static String takeView() {
        Uri u = view;
        view = null;
        return u == null ? null : u.toString();
    }
}
