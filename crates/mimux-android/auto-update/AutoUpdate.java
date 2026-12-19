import android.os.Build;
import android.os.FileObserver;
import android.os.SystemClock;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URL;
import java.nio.channels.FileLock;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Date;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import javax.net.ssl.HttpsURLConnection;

/** USB-started Android 8.1 worker. Its private working directory belongs to the shell. */
public final class AutoUpdate {
    private static final File STOP = new File("stop");
    private static final File APK = new File("/data/local/tmp/mimux-updater/update.apk");
    private static final int CHECK_MINUTES = 5;

    @SuppressWarnings("deprecation") // API 27 has the path-based FileObserver constructor.
    public static void main(String[] args) throws Exception {
        if (Build.VERSION.SDK_INT != 27 || !args[0].matches("[a-z0-9.-]+[.]ts[.]net")) {
            throw new IllegalArgumentException("Expected Android 8.1 and a Tailscale DNS name");
        }
        String base = "https://" + args[0] + "/android-app/";
        String abi = Build.SUPPORTED_ABIS[0];
        try (FileOutputStream file = new FileOutputStream("worker.lock");
                FileLock lock = file.getChannel().tryLock()) {
            if (lock == null) throw new IOException("Already running");
            CountDownLatch stop = new CountDownLatch(1);
            FileObserver observer = new FileObserver(".", FileObserver.CREATE) {
                @Override public void onEvent(int event, String path) {
                    if (STOP.getName().equals(path)) stop.countDown();
                }
            };
            observer.startWatching();
            try {
                while (!STOP.exists()) {
                    try {
                        Files.deleteIfExists(APK.toPath());
                        report(check(base, abi));
                    } catch (Exception error) {
                        report("Check failed: " + error);
                    } finally {
                        Files.deleteIfExists(APK.toPath());
                    }
                    if (stop.await(CHECK_MINUTES, TimeUnit.MINUTES)) break;
                }
            } finally {
                observer.stopWatching();
            }
        }
        // Android's FileObserver thread stays alive after stopWatching.
        System.exit(0);
    }

    private static String check(String base, String abi) throws Exception {
        MimuxPackage installed = MimuxPackage.installed();
        ByteArrayOutputStream body = new ByteArrayOutputStream();
        fetch(base + "release", body, 64 * 1024, 20);
        Release release = Release.newer(body.toString("UTF-8"), abi, installed.version);
        if (release == null) return "No newer " + abi + " release. Installed " + installed.version;

        report("Downloading " + release.version);
        try (FileOutputStream output = new FileOutputStream(APK)) {
            fetch(base + "releases/" + release.version + "/" + abi, output, release.size, 300);
        }
        if (APK.length() != release.size) throw new IOException("Incomplete APK");
        if (STOP.exists()) return "Stopped before installation";
        report("Verifying and installing " + release.version);
        installed.install(APK, release.version);
        return "Updated " + installed.version + " to " + release.version;
    }

    private static void fetch(String url, OutputStream out, int limit, int seconds) throws IOException {
        HttpsURLConnection connection = (HttpsURLConnection) new URL(url).openConnection();
        connection.setConnectTimeout(10000);
        connection.setReadTimeout(10000);
        connection.setInstanceFollowRedirects(false);
        connection.setUseCaches(false);
        long deadline = SystemClock.elapsedRealtime() + TimeUnit.SECONDS.toMillis(seconds);
        try {
            int status = connection.getResponseCode();
            if (status != 200) throw new IOException("HTTP " + status);
            try (InputStream input = connection.getInputStream()) {
                byte[] buffer = new byte[65536];
                int count;
                while ((count = input.read(buffer)) != -1) {
                    limit -= count;
                    if (limit < 0 || SystemClock.elapsedRealtime() >= deadline) {
                        throw new IOException("Download exceeded size or time limit");
                    }
                    out.write(buffer, 0, count);
                }
            }
        } finally {
            connection.disconnect();
        }
    }

    private static void report(String message) throws IOException {
        String line = new Date() + " " + message + "\n";
        Files.write(new File("status").toPath(), line.getBytes(StandardCharsets.UTF_8));
    }
}
