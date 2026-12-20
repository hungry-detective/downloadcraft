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
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Until a release key is set up, release builds are signed with
            // the debug key so they install for testing.
            signingConfig = signingConfigs.getByName("debug")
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
    // One Kotlin standard library: the old jdk7/jdk8 parts that
    // games-activity pulls in clash with the merged one appcompat uses.
    implementation(platform("org.jetbrains.kotlin:kotlin-bom:1.8.22"))
}
