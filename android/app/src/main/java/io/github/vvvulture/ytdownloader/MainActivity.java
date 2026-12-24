package io.github.vvvulture.ytdownloader;

import android.Manifest;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.util.Log;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * The few things Android only offers to Java: activity results, permissions,
 * shared storage, the clipboard and starting a service. Everything else is in
 * the Rust library.
 */
public final class MainActivity extends NativeActivity {
    static {
        // NativeActivity loads the library itself; this makes the native
        // callbacks below resolvable.
        System.loadLibrary("ytdl_app");
    }

    private static final int PICK_FOLDER = 1;

    static native void nativeFolderPicked(String uri);

    static native void nativeCancelAll();

    private boolean busy;
    private boolean askedPermissions;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
    }

    // ---- paths ----

    public String filesDir() {
        return getFilesDir().getAbsolutePath();
    }

    public String cacheDirPath() {
        return getCacheDir().getAbsolutePath();
    }

    public String nativeLibDir() {
        return getApplicationInfo().nativeLibraryDir;
    }

    public String selfCheckRequest() {
        String value = getIntent().getStringExtra("selfcheck");
        return value == null ? "" : value;
    }

    public String log(String message) {
        Log.i("YTDL", message);
        return "";
    }

    public String pasteText() {
        ClipboardManager clipboard = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        ClipData data = clipboard.getPrimaryClip();
        if (data == null || data.getItemCount() == 0) return "";
        CharSequence text = data.getItemAt(0).coerceToText(this);
        return text == null ? "" : text.toString().trim();
    }

    // ---- folders ----

    public void pickFolder(int kind) {
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            intent.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
            try {
                startActivityForResult(intent, PICK_FOLDER);
            } catch (RuntimeException e) {
                Log.w("YTDL", "no folder chooser", e);
                nativeFolderPicked("");
            }
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request != PICK_FOLDER) return;
        Uri uri = result == RESULT_OK && data != null ? data.getData() : null;
        if (uri != null) {
            getContentResolver().takePersistableUriPermission(uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        }
        nativeFolderPicked(uri == null ? "" : uri.toString());
    }

    public String folderLabel(String tree) {
        String id = DocumentsContract.getTreeDocumentId(Uri.parse(tree));
        return id.startsWith("primary:") ? id.substring("primary:".length()) : id;
    }

    /** Returns "" on success, else why not. */
    public String openFolder(String video, String tree) {
        Uri uri;
        if (!tree.isEmpty()) {
            Uri root = Uri.parse(tree);
            uri = DocumentsContract.buildDocumentUriUsingTree(root, DocumentsContract.getTreeDocumentId(root));
        } else {
            String path = video.equals("1") ? "Movies%2FYT-Videos" : "Music%2FYT-Music";
            uri = Uri.parse("content://com.android.externalstorage.documents/document/primary%3A" + path);
        }
        Intent intent = new Intent(Intent.ACTION_VIEW);
        intent.setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {
            startActivity(intent);
            return "";
        } catch (RuntimeException e) {
            return e.toString();
        }
    }

    /**
     * Copies a finished download into shared storage. Returns "" on success,
     * else why not.
     */
    public String publish(String path, String video, String tree) {
        File source = new File(path);
        String name = source.getName();
        String mime = name.endsWith(".mp3") ? "audio/mpeg" : "video/mp4";
        boolean isVideo = video.equals("1");
        try {
            if (!tree.isEmpty()) {
                publishToTree(source, name, mime, Uri.parse(tree));
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                publishToMediaStore(source, name, mime, isVideo);
            } else {
                publishLegacy(source, name, isVideo);
            }
            return "";
        } catch (IOException | RuntimeException e) {
            Log.w("YTDL", "publish failed", e);
            return e.toString();
        }
    }

    private static void copy(File source, OutputStream out) throws IOException {
        if (out == null) throw new IOException("the destination could not be opened");
        try (InputStream in = new FileInputStream(source); OutputStream target = out) {
            byte[] buffer = new byte[256 * 1024];
            int n;
            while ((n = in.read(buffer)) > 0) target.write(buffer, 0, n);
        }
    }

    private void publishToTree(File source, String name, String mime, Uri tree) throws IOException {
        ContentResolver resolver = getContentResolver();
        Uri folder = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree));
        Uri file = DocumentsContract.createDocument(resolver, folder, mime, name);
        if (file == null) throw new IOException("the folder refused a new file");
        try {
            copy(source, resolver.openOutputStream(file));
        } catch (IOException e) {
            DocumentsContract.deleteDocument(resolver, file);
            throw e;
        }
    }

    private void publishToMediaStore(File source, String name, String mime, boolean video) throws IOException {
        ContentResolver resolver = getContentResolver();
        Uri collection = video
                ? MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                : MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY);
        ContentValues values = new ContentValues();
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
        values.put(MediaStore.MediaColumns.MIME_TYPE, mime);
        values.put(MediaStore.MediaColumns.RELATIVE_PATH,
                video ? Environment.DIRECTORY_MOVIES + "/YT-Videos" : Environment.DIRECTORY_MUSIC + "/YT-Music");
        // Hidden from other apps until the copy is complete.
        values.put(MediaStore.MediaColumns.IS_PENDING, 1);
        Uri item = resolver.insert(collection, values);
        if (item == null) throw new IOException("the media library refused a new file");
        try {
            copy(source, resolver.openOutputStream(item));
        } catch (IOException | RuntimeException e) {
            resolver.delete(item, null, null);
            throw e;
        }
        values.clear();
        values.put(MediaStore.MediaColumns.IS_PENDING, 0);
        resolver.update(item, values, null, null);
    }

    private void publishLegacy(File source, String name, boolean video) throws IOException {
        File folder = new File(Environment.getExternalStoragePublicDirectory(
                video ? Environment.DIRECTORY_MOVIES : Environment.DIRECTORY_MUSIC),
                video ? "YT-Videos" : "YT-Music");
        if (!folder.isDirectory() && !folder.mkdirs()) {
            throw new IOException("storage permission is needed for " + folder);
        }
        File target = new File(folder, name);
        copy(source, new FileOutputStream(target));
        MediaScannerConnection.scanFile(this, new String[]{target.getAbsolutePath()}, null, null);
    }

    // ---- background work ----

    private void askPermissions() {
        if (askedPermissions) return;
        askedPermissions = true;
        String needed = null;
        if (Build.VERSION.SDK_INT >= 33) {
            needed = Manifest.permission.POST_NOTIFICATIONS;
        } else if (Build.VERSION.SDK_INT < 29) {
            needed = Manifest.permission.WRITE_EXTERNAL_STORAGE;
        }
        if (needed != null && checkSelfPermission(needed) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{needed}, 1);
        }
    }

    /** Runs a foreground service while downloads are in progress. */
    public void setBusy(boolean active, String text, int percent) {
        runOnUiThread(() -> {
            if (active) askPermissions();
            if (!active && !busy) return;
            busy = active;
            Intent intent = new Intent(this, DownloadService.class);
            if (!active) {
                stopService(intent);
                return;
            }
            intent.putExtra("text", text);
            intent.putExtra("percent", percent);
            try {
                if (Build.VERSION.SDK_INT >= 26) {
                    startForegroundService(intent);
                } else {
                    startService(intent);
                }
            } catch (RuntimeException e) {
                // Not allowed to start from the background: the download goes on.
                Log.w("YTDL", "service not started", e);
            }
        });
    }

    @Override
    public void onBackPressed() {
        // Keep downloading instead of closing.
        if (busy) {
            moveTaskToBack(true);
        } else {
            super.onBackPressed();
        }
    }
}
