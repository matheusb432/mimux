import android.content.pm.Signature;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/** A signed, standalone Mimux release as read by Android 8.1. */
final class MimuxPackage {
    private static final String APPLICATION_ID = "com.mimux.android";
    private final Signature signer;
    final int version;

    private MimuxPackage(File apk) throws Exception {
        // The shell process has no app Context. Ask Android's parser to verify the APK
        // and collect its certificates before trusting any of its manifest fields.
        Class<?> parser = Class.forName("android.content.pm.PackageParser");
        int flags = parser.getField("PARSE_COLLECT_CERTIFICATES").getInt(null);
        Object info = parser.getMethod("parseApkLite", File.class, int.class).invoke(null, apk, flags);
        Class<?> type = info.getClass();
        Signature[] signatures = (Signature[]) type.getField("signatures").get(info);
        if (!APPLICATION_ID.equals(type.getField("packageName").get(info))
                || type.getField("splitName").get(info) != null
                || type.getField("debuggable").getBoolean(info)
                || signatures == null || signatures.length != 1 || signatures[0] == null) {
            throw new IOException("Expected a signed Mimux release APK");
        }
        signer = signatures[0];
        version = type.getField("versionCode").getInt(info);
    }

    static MimuxPackage installed() throws Exception {
        String result = pm("path", APPLICATION_ID);
        if (!result.startsWith("package:/") || result.contains("\n")) {
            throw new IOException("Expected one installed Mimux APK");
        }
        return new MimuxPackage(new File(result.substring("package:".length())));
    }

    void install(File file, int expectedVersion) throws Exception {
        MimuxPackage candidate = new MimuxPackage(file);
        if (!signer.equals(candidate.signer)) {
            throw new IOException("Mimux signing certificate changed");
        }
        if (candidate.version != expectedVersion || candidate.version <= version) {
            throw new IOException("APK is not the advertised newer Mimux version");
        }
        pm("install", "-r", file.getAbsolutePath());
        MimuxPackage updated = installed();
        if (updated.version != expectedVersion || !signer.equals(updated.signer)) {
            throw new IOException("Android did not install the expected Mimux release");
        }
    }

    private static String pm(String... arguments) throws Exception {
        ProcessBuilder command = new ProcessBuilder("/system/bin/sh", "/system/bin/pm").redirectErrorStream(true);
        command.environment().remove("CLASSPATH");
        java.util.Collections.addAll(command.command(), arguments);
        Process process = command.start();
        try (InputStream output = process.getInputStream()) {
            process.getOutputStream().close();
            if (!process.waitFor(90, TimeUnit.SECONDS)) {
                throw new IOException("pm " + arguments[0] + " timed out");
            }
            byte[] buffer = new byte[4096];
            int size = 0;
            while (size < buffer.length) {
                int read = output.read(buffer, size, buffer.length - size);
                if (read == -1) break;
                size += read;
            }
            String result = new String(buffer, 0, size, StandardCharsets.UTF_8).trim();
            if (size == buffer.length || process.exitValue() != 0) {
                throw new IOException("pm " + arguments[0] + " failed: " + result);
            }
            return result;
        } finally {
            if (process.isAlive()) process.destroyForcibly();
        }
    }
}
