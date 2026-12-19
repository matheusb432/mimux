import java.io.IOException;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The tower's newer APK for the phone's architecture. */
final class Release {
    final int version;
    final int size;

    private Release(int version, int size) {
        this.version = version;
        this.size = size;
    }

    static Release newer(String json, String abi, int installedVersion) throws IOException {
        try {
            JSONObject release = new JSONObject(json);
            int version = positive(release, "version_code", Integer.MAX_VALUE);
            if (version <= installedVersion) return null;

            JSONArray apks = release.getJSONArray("apks");
            for (int i = 0; i < apks.length(); i++) {
                JSONObject apk = apks.getJSONObject(i);
                if (abi.equals(apk.getString("abi"))) {
                    return new Release(version, positive(apk, "size", 256 * 1024 * 1024));
                }
            }
            return null;
        } catch (JSONException error) {
            throw new IOException("Invalid Mimux release", error);
        }
    }

    private static int positive(JSONObject object, String key, int max) throws JSONException {
        Object value = object.get(key);
        if (!(value instanceof Integer) || (int) value <= 0 || (int) value > max) {
            throw new JSONException("Invalid " + key);
        }
        return (int) value;
    }
}
