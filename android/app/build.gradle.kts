plugins {
    id("com.android.application")
}

// Version and signing come from the build (see `cargo xtask android`).
val appVersion = providers.gradleProperty("appVersion").getOrElse("0.0.0")
val (major, minor, patch) = appVersion.substringBefore('-').split('.').map(String::toInt)
val keystore = providers.environmentVariable("ANDROID_KEYSTORE").orNull

android {
    namespace = "io.github.vvvulture.ytdownloader"
    compileSdk = 36
    ndkVersion = "27.3.13750724"

    defaultConfig {
        applicationId = "io.github.vvvulture.ytdownloader"
        // CPython's Android builds start at API 24.
        minSdk = 24
        targetSdk = 36
        versionCode = major * 1_000_000 + minor * 1_000 + patch
        versionName = appVersion
    }

    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            // Without a release key the APK is signed with the debug key: it
            // installs, but can't upgrade a build signed with a different one.
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
