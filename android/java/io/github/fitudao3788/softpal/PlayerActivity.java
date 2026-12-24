package io.github.fitudao3788.softpal;

import android.app.Activity;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.util.Log;
import android.view.Display;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * The window of the player. Everything in it is painted by the library, which also calls the methods below that take two
 * texts. They return null if something did not work.
 */
public class PlayerActivity extends NativeActivity {
    private static final String TAG = "softpal-rs";
    private static final int CHOOSE_FOLDER = 1;
    private static final int READ_AND_WRITE =
            Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;

    /** Remembers the folder chosen last, where the dialog starts the next time. */
    private static final String LAST_FOLDER = "last folder";

    /** The answer of the user, empty if no folder was chosen. */
    private final LinkedBlockingQueue<String> chosen = new LinkedBlockingQueue<>();

    /** How the screen was asked to work last. */
    private int wantedMode;

    @Override
    protected void onCreate(Bundle state) {
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams look = getWindow().getAttributes();
            look.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(look);
        }
        super.onCreate(state);
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            hideBars();
        }
    }

    @SuppressWarnings("deprecation")
    private void hideBars() {
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController bars = getWindow().getInsetsController();
            bars.setSystemBarsBehavior(
                    WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    /** Lets the screen show at most so many pictures a second. Returns how many it could show. */
    @SuppressWarnings({"unused", "deprecation"})
    String chooseRefreshRate(String most, String nothing) {
        Display screen = getWindowManager().getDefaultDisplay();
        Display.Mode now = screen.getMode();
        Display.Mode wanted = now;
        float limit = Long.parseLong(most) + 0.5f;
        float highest = 0;
        for (Display.Mode mode : screen.getSupportedModes()) {
            float rate = mode.getRefreshRate();
            if (mode.getPhysicalWidth() != now.getPhysicalWidth()
                    || mode.getPhysicalHeight() != now.getPhysicalHeight()) {
                continue;
            }
            highest = Math.max(highest, rate);
            if (rate <= limit
                    && (wanted.getRefreshRate() > limit || rate > wanted.getRefreshRate())) {
                wanted = mode;
            }
        }
        int id = wanted.getModeId();
        if (id != wantedMode) {
            wantedMode = id;
            runOnUiThread(() -> {
                WindowManager.LayoutParams look = getWindow().getAttributes();
                look.preferredDisplayModeId = id;
                getWindow().setAttributes(look);
            });
        }
        return String.valueOf(Math.round(highest));
    }

    /** Shows the folders of the system and waits until one is chosen. */
    @SuppressWarnings("unused")
    String chooseFolder(String none, String nothing) {
        chosen.clear();
        runOnUiThread(() -> {
            try {
                Intent dialog = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
                        .addFlags(READ_AND_WRITE | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION);
                String last = getPreferences(MODE_PRIVATE).getString(LAST_FOLDER, null);
                if (last != null) {
                    dialog.putExtra(DocumentsContract.EXTRA_INITIAL_URI, Uri.parse(last));
                }
                startActivityForResult(dialog, CHOOSE_FOLDER);
            } catch (ActivityNotFoundException error) {
                Log.w(TAG, error);
                chosen.add("");
            }
        });
        try {
            String answer = chosen.take();
            return answer.isEmpty() ? null : answer;
        } catch (InterruptedException error) {
            return null;
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request != CHOOSE_FOLDER) {
            super.onActivityResult(request, result, data);
            return;
        }
        Uri tree = result == Activity.RESULT_OK && data != null ? data.getData() : null;
        if (tree == null) {
            chosen.add("");
            return;
        }
        getContentResolver().takePersistableUriPermission(tree, READ_AND_WRITE);
        String id = DocumentsContract.getTreeDocumentId(tree);
        String folder = DocumentsContract.buildDocumentUriUsingTree(tree, id).toString();
        getPreferences(MODE_PRIVATE).edit().putString(LAST_FOLDER, folder).apply();
        chosen.add(folder);
    }

    /** One line for each item: address, kind, time of the last change and name. */
    @SuppressWarnings("unused")
    String listFolder(String folder, String nothing) {
        Uri address = Uri.parse(folder);
        Uri content = DocumentsContract.buildChildDocumentsUriUsingTree(
                address, DocumentsContract.getDocumentId(address));
        String[] columns = {
            Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_MIME_TYPE,
            Document.COLUMN_LAST_MODIFIED,
            Document.COLUMN_DISPLAY_NAME,
        };
        StringBuilder list = new StringBuilder();
        try (Cursor item = getContentResolver().query(content, columns, null, null, null)) {
            while (item != null && item.moveToNext()) {
                boolean isFolder = Document.MIME_TYPE_DIR.equals(item.getString(1));
                list.append(DocumentsContract.buildDocumentUriUsingTree(address, item.getString(0)))
                        .append(isFolder ? "\tfolder\t" : "\tfile\t")
                        .append(item.getLong(2))
                        .append('\t')
                        .append(item.getString(3))
                        .append('\n');
            }
            return item == null ? null : list.toString();
        } catch (Exception error) {
            return failed(error);
        }
    }

    @SuppressWarnings("unused")
    String nameOf(String address, String nothing) {
        String[] columns = {Document.COLUMN_DISPLAY_NAME};
        Uri uri = Uri.parse(address);
        try (Cursor item = getContentResolver().query(uri, columns, null, null, null)) {
            if (item != null && item.moveToFirst()) {
                return item.getString(0);
            }
        } catch (Exception error) {
            failed(error);
        }
        // Something that is gone is still called by the end of its address.
        String id = DocumentsContract.getDocumentId(uri);
        return id.substring(Math.max(id.lastIndexOf('/'), id.lastIndexOf(':')) + 1);
    }

    /** Opens a file and gives its number away. */
    @SuppressWarnings("unused")
    String openFile(String file, String mode) {
        try (ParcelFileDescriptor open =
                getContentResolver().openFileDescriptor(Uri.parse(file), mode)) {
            return open == null ? null : String.valueOf(open.detachFd());
        } catch (Exception error) {
            return failed(error);
        }
    }

    @SuppressWarnings("unused")
    String createFile(String folder, String name) {
        return create(folder, "application/octet-stream", name);
    }

    @SuppressWarnings("unused")
    String createFolder(String folder, String name) {
        return create(folder, Document.MIME_TYPE_DIR, name);
    }

    private String create(String folder, String kind, String name) {
        try {
            return text(DocumentsContract.createDocument(
                    getContentResolver(), Uri.parse(folder), kind, name));
        } catch (Exception error) {
            return failed(error);
        }
    }

    @SuppressWarnings("unused")
    String renameFile(String file, String name) {
        try {
            return text(DocumentsContract.renameDocument(
                    getContentResolver(), Uri.parse(file), name));
        } catch (Exception error) {
            return failed(error);
        }
    }

    @SuppressWarnings("unused")
    String removeFile(String file, String nothing) {
        try {
            boolean done = DocumentsContract.deleteDocument(getContentResolver(), Uri.parse(file));
            return done ? file : null;
        } catch (Exception error) {
            return failed(error);
        }
    }

    private static String text(Uri address) {
        return address == null ? null : address.toString();
    }

    private static String failed(Exception error) {
        Log.w(TAG, error);
        return null;
    }
}
