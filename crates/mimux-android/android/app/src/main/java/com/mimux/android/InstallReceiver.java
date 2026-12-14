package com.mimux.android;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.os.Build;
import android.util.Log;

/**
 * Takes Android's installer's reports on an update the app committed: shows the user Android's
 * confirmation when it asks for one, and tells the library how the install finished.
 */
public final class InstallReceiver extends BroadcastReceiver {
    private static final String LOG_TAG = "mimux";

    @Override
    public void onReceive(Context context, Intent intent) {
        int status =
                intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent confirmation = confirmation(intent);
            if (confirmation != null) {
                context.startActivity(confirmation.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                return;
            }
            status = PackageInstaller.STATUS_FAILURE;
        }
        Log.i(
                LOG_TAG,
                "the update's install finished with status "
                        + status
                        + ": "
                        + intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        Updater.installFinished(status);
    }

    // Android 13 replaces the untyped getter, which the older Androids the app runs on need.
    @SuppressWarnings("deprecation")
    private static Intent confirmation(Intent intent) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            return intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class);
        }
        return intent.getParcelableExtra(Intent.EXTRA_INTENT);
    }
}
