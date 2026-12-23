// Download Craft for Android. The program itself is libdownloadcraft.so,
// built from the Rust source by `cargo ndk` (android/rust, see README.md)
// into app/src/main/jniLibs before Gradle runs.
plugins {
    id("com.android.application")
}

// The app's version: the root Cargo.toml's first `version = ` line.
val appVersion: String = rootDir.resolve("../Cargo.toml").readLines()
    .first { it.startsWith("version = ") }
    .substringAfter('"').substringBefore('"')

android {
    namespace = "com.downloadcraft.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.downloadcraft.app"
        minSdk = 26
        targetSdk = 35
        // 0.11.30 -> 1130 (major*100000 + minor*100 + patch... kept simple)
        val parts = appVersion.split('.').map { it.toIntOrNull() ?: 0 }
        versionCode = parts[0] * 1_000_000 + parts.getOrElse(1) { 0 } * 1_000 + parts.getOrElse(2) { 0 }
        versionName = appVersion
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    // The release key: DC_KEYSTORE (path), DC_KEYSTORE_PASSWORD, DC_KEY_ALIAS,
    // DC_KEY_PASSWORD (CI fills them from the ANDROID_* secrets). Without
    // them the release APK is signed with the debug key, so it installs for
    // testing but cannot update a copy signed with another key.
    val keystore = System.getenv("DC_KEYSTORE")?.takeIf { it.isNotBlank() && file(it).exists() }
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("DC_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("DC_KEY_ALIAS")
                // PKCS12 keystores (keytool's default) use one password for both.
                keyPassword = System.getenv("DC_KEY_PASSWORD")?.takeIf { it.isNotBlank() }
                    ?: System.getenv("DC_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        // `gradlew assembleDebug -PbesideRelease`: installs next to the release app.
        debug {
            if (project.hasProperty("besideRelease")) applicationIdSuffix = ".test"
        }
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            // The Rust library is already stripped.
            keepDebugSymbols += "**/libdownloadcraft.so"
        }
    }
}

dependencies {
    // GameActivity's Java side; android-activity (Rust) brings its own C glue,
    // so no prefab. 4.4.0 is the version android-activity 0.6 is made for.
    implementation("androidx.games:games-activity:4.4.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.core:core:1.13.1")
    // User scripts in every frame (addDocumentStartJavaScript), like Tampermonkey.
    implementation("androidx.webkit:webkit:1.12.1")
    // Pairing with a PC by its QR code (Google's scanner; no camera permission).
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    // One Kotlin standard library: the old jdk7/jdk8 parts that
    // games-activity pulls in clash with the merged one appcompat uses.
    implementation(platform("org.jetbrains.kotlin:kotlin-bom:1.8.22"))
}
