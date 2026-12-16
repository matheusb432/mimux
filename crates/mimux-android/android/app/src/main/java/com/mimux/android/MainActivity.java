package com.mimux.android;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Bundle;
import com.google.zxing.client.android.Intents.Scan;
import com.journeyapps.barcodescanner.CaptureActivity;

/**
 * NativeActivity runs the Rust library's android_main; this subclass also lets the library update
 * the app and starts the wake relay.
 */
public final class MainActivity extends NativeActivity {
    private static final int NOTIFICATION_PERMISSION_REQUEST = 1;
    private static final int SCAN_COMPUTERS = 2;

    private static native void scanFinished(String text);

    // Called on the Android UI thread by the Rust library.
    private void scanComputers() {
        Intent scan = new Intent(this, CaptureActivity.class)
                .setAction(Scan.ACTION)
                .putExtra(Scan.MODE, Scan.QR_CODE_MODE)
                // Terminal themes can invert the QR code.
                .putExtra(Scan.SCAN_TYPE, Scan.MIXED_SCAN)
                .putExtra(Scan.CHARACTER_SET, "UTF-8")
                .putExtra(Scan.BEEP_ENABLED, false)
                .putExtra(Scan.ORIENTATION_LOCKED, false)
                .putExtra(Scan.PROMPT_MESSAGE, getString(R.string.scan_computers, "mimux wake --qr"));
        startActivityForResult(scan, SCAN_COMPUTERS);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode == SCAN_COMPUTERS) {
            scanFinished(resultCode == RESULT_OK && data != null
                    ? data.getStringExtra(Scan.RESULT) : null);
        } else {
            super.onActivityResult(requestCode, resultCode, data);
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Before android_main starts, so the home screen finds the update from its first frame.
        Updater.start(this);
        super.onCreate(savedInstanceState);
        startForegroundService(new Intent(this, RelayService.class));
        // From Android 13 the relay's notification shows only once the user allows notifications.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(
                    new String[] {Manifest.permission.POST_NOTIFICATIONS},
                    NOTIFICATION_PERMISSION_REQUEST);
        }
    }
}
