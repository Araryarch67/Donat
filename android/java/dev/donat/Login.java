// Sign-in page for Android. A native app cannot create a WebView without Java code, so Donat
// ships this one class as android/classes.dex inside its library and loads it at run time.
// Rebuild after editing (JDK 17 and the Android SDK):
//   javac --release 8 -cp $ANDROID_HOME/platforms/android-35/android.jar -d build android/java/dev/donat/Login.java
//   d8 --min-api 26 --lib $ANDROID_HOME/platforms/android-35/android.jar --output android build/dev/donat/*.class
package dev.donat;

import android.app.Activity;
import android.app.Dialog;
import android.content.DialogInterface;
import android.graphics.Color;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;

public final class Login {
    /** 0 nothing open, 1 page open, 2 closed (cookies are ready to read). */
    private static volatile int state;

    public static int state() {
        return state;
    }

    /** Every cookie the WebView holds for url, HttpOnly ones included, as "a=1; b=2". */
    public static String cookies(String url) {
        return CookieManager.getInstance().getCookie(url);
    }

    public static void open(final Activity act, final String url, final String title) {
        state = 1;
        act.runOnUiThread(new Runnable() {
            public void run() {
                final CookieManager cm = CookieManager.getInstance();
                cm.setAcceptCookie(true);
                final Dialog d = new Dialog(act, android.R.style.Theme_DeviceDefault_NoActionBar);
                final WebView web = new WebView(act);
                cm.setAcceptThirdPartyCookies(web, true);
                WebSettings s = web.getSettings();
                s.setJavaScriptEnabled(true);
                s.setDomStorageEnabled(true);
                // Pages that open a new window ("Continue with ...") load in this one instead.
                s.setSupportMultipleWindows(false);
                web.setWebViewClient(new WebViewClient());

                LinearLayout bar = new LinearLayout(act);
                bar.setOrientation(LinearLayout.HORIZONTAL);
                bar.setPadding(24, 8, 8, 8);
                bar.setBackgroundColor(Color.rgb(12, 11, 10));
                TextView label = new TextView(act);
                label.setText(title);
                label.setTextColor(Color.rgb(232, 225, 212));
                label.setTextSize(15);
                bar.addView(label, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                Button done = new Button(act);
                done.setText("Done");
                done.setOnClickListener(new View.OnClickListener() {
                    public void onClick(View v) {
                        d.dismiss();
                    }
                });
                bar.addView(done);
                ((LinearLayout.LayoutParams) label.getLayoutParams()).gravity = android.view.Gravity.CENTER_VERTICAL;

                LinearLayout root = new LinearLayout(act);
                root.setOrientation(LinearLayout.VERTICAL);
                root.setBackgroundColor(Color.rgb(12, 11, 10));
                // Keeps the bar below the status bar and the page above the navigation bar.
                root.setFitsSystemWindows(true);
                root.addView(bar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
                root.addView(web, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
                d.setContentView(root);
                d.setOnKeyListener(new DialogInterface.OnKeyListener() {
                    public boolean onKey(DialogInterface di, int code, KeyEvent e) {
                        // Back steps back through the sign-in pages before it closes them.
                        if (code == KeyEvent.KEYCODE_BACK && e.getAction() == KeyEvent.ACTION_UP && web.canGoBack()) {
                            web.goBack();
                            return true;
                        }
                        return code == KeyEvent.KEYCODE_BACK && web.canGoBack();
                    }
                });
                d.setOnDismissListener(new DialogInterface.OnDismissListener() {
                    public void onDismiss(DialogInterface di) {
                        cm.flush();
                        web.destroy();
                        state = 2;
                    }
                });
                web.loadUrl(url);
                d.show();
            }
        });
    }
}
