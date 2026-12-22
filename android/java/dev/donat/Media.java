package dev.donat;

import android.app.Activity;
import android.app.Dialog;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.media.MediaMetadataRetriever;
import android.media.MediaPlayer;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.MimeTypeMap;
import android.widget.FrameLayout;
import android.widget.MediaController;
import android.widget.Toast;
import android.widget.VideoView;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;

/** The phone's own media index, decoders, player and share sheet, for the Gallery. */
public final class Media {
    /** Every photo and video on the phone: "path, i or v, bytes, taken (ms), length (ms)" per line, tab separated. */
    public static String list(Context c) {
        StringBuilder out = new StringBuilder();
        list(c, MediaStore.Images.Media.EXTERNAL_CONTENT_URI, 'i', out);
        list(c, MediaStore.Video.Media.EXTERNAL_CONTENT_URI, 'v', out);
        return out.toString();
    }

    private static void list(Context c, Uri from, char kind, StringBuilder out) {
        String[] cols = kind == 'v'
            ? new String[] {"_data", "_size", "datetaken", "date_modified", "duration"}
            : new String[] {"_data", "_size", "datetaken", "date_modified"};
        try (Cursor q = c.getContentResolver().query(from, cols, null, null, null)) {
            while (q != null && q.moveToNext()) {
                String path = q.getString(0);
                if (path == null || path.indexOf('\t') >= 0 || path.indexOf('\n') >= 0) {
                    continue;
                }
                long taken = q.getLong(2) > 0 ? q.getLong(2) : q.getLong(3) * 1000;
                out.append(path).append('\t').append(kind).append('\t').append(q.getLong(1)).append('\t').append(taken)
                    .append('\t').append(kind == 'v' ? q.getLong(4) : 0).append('\n');
            }
        }
    }

    /** Upright picture (or a frame of a video) at most max pixels a side, as {width, height, ARGB...}; null if unreadable. */
    public static int[] decode(String path, boolean video, final int max) throws IOException {
        Bitmap b;
        if (video) {
            MediaMetadataRetriever r = new MediaMetadataRetriever();
            try {
                r.setDataSource(path);
                b = r.getFrameAtTime();
            } finally {
                r.release();
            }
            if (b == null) {
                return null;
            }
            float s = max / (float) Math.max(b.getWidth(), b.getHeight());
            if (s < 1) {
                b = Bitmap.createScaledBitmap(b, Math.max(1, Math.round(b.getWidth() * s)), Math.max(1, Math.round(b.getHeight() * s)), true);
            }
        } else if (Build.VERSION.SDK_INT >= 28) {
            b = ImageDecoder.decodeBitmap(ImageDecoder.createSource(new File(path)), new ImageDecoder.OnHeaderDecodedListener() {
                public void onHeaderDecoded(ImageDecoder d, ImageDecoder.ImageInfo info, ImageDecoder.Source src) {
                    d.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                    int w = info.getSize().getWidth(), h = info.getSize().getHeight();
                    float s = max / (float) Math.max(w, h);
                    if (s < 1) {
                        d.setTargetSize(Math.max(1, Math.round(w * s)), Math.max(1, Math.round(h * s)));
                    }
                }
            });
        } else {
            return null; // Android 8: Donat's own decoder does it
        }
        int w = b.getWidth(), h = b.getHeight();
        int[] px = new int[2 + w * h];
        px[0] = w;
        px[1] = h;
        b.getPixels(px, 2, w, 0, 0, w, h);
        b.recycle();
        return px;
    }

    /** A readable file for what another app sent: the original when Donat may read it, else a copy in dir. */
    public static String file(Context c, String uri, String dir) throws IOException {
        Uri u = Uri.parse(uri);
        if ("file".equals(u.getScheme())) {
            return u.getPath();
        }
        String name = null;
        try (Cursor q = c.getContentResolver().query(u, new String[] {"_data"}, null, null, null)) {
            if (q != null && q.moveToFirst() && q.getString(0) != null && new File(q.getString(0)).canRead()) {
                return q.getString(0);
            }
        } catch (RuntimeException e) {
            // Most apps' providers have no such column.
        }
        try (Cursor q = c.getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (q != null && q.moveToFirst()) {
                name = q.getString(0);
            }
        } catch (RuntimeException e) {
            // Named below.
        }
        // The name comes from the other app: only its last part, so it cannot leave dir.
        name = new File(name == null ? "shared" : name).getName();
        String type = c.getContentResolver().getType(u);
        String ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(type);
        if (name.lastIndexOf('.') < 0 && ext != null) {
            name += "." + ext;
        }
        if (name.isEmpty() || name.equals("..") || name.equals(".")) {
            name = "shared";
        }
        File to = new File(dir, name);
        try (InputStream in = c.getContentResolver().openInputStream(u); OutputStream out = new FileOutputStream(to)) {
            byte[] buf = new byte[1 << 16];
            for (int n; (n = in.read(buf)) > 0; ) {
                out.write(buf, 0, n);
            }
        }
        return to.getPath();
    }

    /** Tells the phone's media index that these files appeared, changed or are gone. */
    public static void scan(Context c, String[] paths) {
        MediaScannerConnection.scanFile(c, paths, null, null);
    }

    /** Opens the share sheet for these files, or (view) another app that shows the first one. */
    public static void send(final Activity act, final String[] paths, final boolean view) {
        final ArrayList<Uri> uris = new ArrayList<>();
        final int[] left = {paths.length};
        // Other apps cannot read a bare path; the media index hands out a link they can open.
        MediaScannerConnection.scanFile(act, paths, null, new MediaScannerConnection.OnScanCompletedListener() {
            public void onScanCompleted(final String path, final Uri uri) {
                act.runOnUiThread(new Runnable() {
                    public void run() {
                        if (uri != null) {
                            uris.add(uri);
                        }
                        if (--left[0] == 0) {
                            start(act, uris, view);
                        }
                    }
                });
            }
        });
    }

    private static void start(Activity act, ArrayList<Uri> uris, boolean view) {
        if (uris.isEmpty()) {
            Toast.makeText(act, "Android can't hand this file to other apps", Toast.LENGTH_LONG).show();
            return;
        }
        String type = act.getContentResolver().getType(uris.get(0));
        for (Uri u : uris) {
            String t = act.getContentResolver().getType(u);
            if (type == null || !type.equals(t)) {
                type = "*/*";
            }
        }
        Intent i;
        if (view) {
            i = new Intent(Intent.ACTION_VIEW).setDataAndType(uris.get(0), type);
        } else if (uris.size() == 1) {
            i = new Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uris.get(0));
        } else {
            i = new Intent(Intent.ACTION_SEND_MULTIPLE).setType(type).putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris);
        }
        act.startActivity(Intent.createChooser(i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null));
    }

    /** Full-screen player with sound and a seek bar; Back closes it. */
    public static void play(final Activity act, final String path) {
        act.runOnUiThread(new Runnable() {
            public void run() {
                final Dialog d = new Dialog(act, android.R.style.Theme_Black_NoTitleBar_Fullscreen);
                final VideoView video = new VideoView(act);
                MediaController bar = new MediaController(act) {
                    @Override
                    public boolean dispatchKeyEvent(KeyEvent e) {
                        // The stock bar uses Back only to hide itself.
                        if (e.getKeyCode() == KeyEvent.KEYCODE_BACK) {
                            if (e.getAction() == KeyEvent.ACTION_UP) {
                                d.dismiss();
                            }
                            return true;
                        }
                        return super.dispatchKeyEvent(e);
                    }
                };
                video.setMediaController(bar);
                video.setOnPreparedListener(new MediaPlayer.OnPreparedListener() {
                    public void onPrepared(MediaPlayer m) {
                        video.start();
                    }
                });
                FrameLayout root = new FrameLayout(act);
                root.addView(video, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));
                bar.setAnchorView(root);
                d.setContentView(root);
                d.getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                d.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
                    public void onDismiss(android.content.DialogInterface di) {
                        video.stopPlayback();
                    }
                });
                video.setVideoPath(path);
                d.show();
            }
        });
    }
}
