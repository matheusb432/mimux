import android.os.Build;
import java.io.File;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.lang.reflect.InvocationTargetException;
import java.nio.file.Files;

/** Exercises the offline update path with a signed replacement on the API 27 emulator. */
public final class UpdateCheck {
    public static void main(String[] args) throws Exception {
        if (Build.VERSION.SDK_INT != 27
                || !("ranchu".equals(Build.HARDWARE) || "goldfish".equals(Build.HARDWARE))) {
            throw new IllegalStateException("Run on the Android 8.1 emulator");
        }
        File apk = new File(args[0]);
        int version = Integer.parseInt(args[1]);
        MimuxPackage installed = MimuxPackage.installed();
        String json = "{\"version_name\":\"sample\",\"version_code\":" + version
                + ",\"apks\":[{\"abi\":\"armeabi-v7a\",\"size\":128},"
                + "{\"abi\":\"x86\",\"size\":" + apk.length() + "}]}";
        Release release = Release.newer(json, "x86", installed.version);
        if (release == null || release.version != version || release.size != apk.length()) {
            throw new AssertionError("Expected the newer x86 build");
        }
        if (Release.newer(json, "x86", version) != null
                || Release.newer(json, "arm64-v8a", installed.version) != null) {
            throw new AssertionError("Offered a stale or incompatible release");
        }

        File damaged = new File(apk.getParentFile(), "damaged.apk");
        Files.copy(apk.toPath(), damaged.toPath());
        try {
            try (RandomAccessFile bytes = new RandomAccessFile(damaged, "rw")) {
                long offset = bytes.length() / 2;
                bytes.seek(offset);
                int original = bytes.readUnsignedByte();
                bytes.seek(offset);
                bytes.writeByte(original ^ 1);
            }
            expectRejection(installed, damaged, version);
        } finally {
            Files.delete(damaged.toPath());
        }
        expectRejection(installed, apk, version + 1);
        installed.install(apk, release.version);
        MimuxPackage updated = MimuxPackage.installed();
        if (updated.version != version) throw new AssertionError("Update did not install");
        expectRejection(updated, apk, version);
        System.out.println("Verified Mimux upgrade from " + installed.version + " to " + version);
    }

    private static void expectRejection(MimuxPackage installed, File apk, int version)
            throws Exception {
        try {
            installed.install(apk, version);
            throw new AssertionError("Accepted an invalid update");
        } catch (IOException | InvocationTargetException rejected) {
            if (MimuxPackage.installed().version != installed.version) {
                throw new AssertionError("Rejected install changed the installed version", rejected);
            }
        }
    }
}
