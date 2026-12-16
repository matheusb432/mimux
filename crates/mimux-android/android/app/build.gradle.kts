import java.util.Properties

plugins {
    id("com.android.application")
}

dependencies {
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    implementation("com.google.zxing:core:3.5.4")
    // CaptureActivity uses AndroidX for its runtime camera permission request.
    implementation("androidx.core:core:1.20.0")
}

// The ABIs whose Rust libraries `just android build` put in jniLibs; each gets its own APK.
val abis = providers.gradleProperty("mimux.abis").get().split(",")
// The fingerprint of the build's sources, which `just android update` reads back from the installed
// app to tell whether its sources changed.
val sourceFingerprint = providers.gradleProperty("mimux.sourceFingerprint").orNull
// The release key's properties file lives outside the repository.
val signingProperties = providers.gradleProperty("mimux.signing").orNull?.let(::file)
// Lint configures the project without signing or reserving a build number.
val buildVersionCode = providers.gradleProperty("mimux.versionCode").orNull?.toInt()
    ?: if (signingProperties == null) 1 else error("Signed builds need mimux.versionCode")

android {
    namespace = "com.mimux.android"
    compileSdk = 37
    buildToolsVersion = "37.0.0"
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = providers.gradleProperty("mimux.applicationId").get()
        minSdk = providers.gradleProperty("mimux.minSdk").get().toInt()
        targetSdk = 37
        versionCode = buildVersionCode
        versionName = listOfNotNull("0.1.0", sourceFingerprint).joinToString("+")
    }

    signingConfigs {
        if (signingProperties != null) {
            create("release") {
                val key = Properties().apply { signingProperties.inputStream().use(::load) }
                storeFile = signingProperties.resolveSibling(key.getProperty("storeFile"))
                storePassword = key.getProperty("storePassword")
                keyAlias = key.getProperty("keyAlias")
                keyPassword = key.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
    }

    splits {
        abi {
            isEnable = true
            reset()
            include(*abis.toTypedArray())
            isUniversalApk = false
        }
    }

    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }

    lint {
        warningsAsErrors = true
        // Lint cannot read the ABI list from the Gradle property; every build but a device's
        // includes x86 and x86_64.
        disable += "ChromeOsAbiSupport"
        // The launcher icon has no monochrome layer, so Android 13 and newer show it unthemed.
        disable += "MonochromeLauncherIcon"
    }
}
