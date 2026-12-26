plugins {
    id("com.android.application")
}

android {
    namespace = "ai.smalltalk.android"
    compileSdk = 37

    defaultConfig {
        applicationId = "ai.smalltalk.android"
        minSdk = 29
        targetSdk = 37
        // Launchers and side panels keep an app's old icon until the version changes.
        versionCode = (findProperty("versionCode") as String?)?.toInt() ?: 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a") }
    }

    // The Kotlin half of Rune, the window toolkit, from the same place as its Rust half (build-apk.py passes it).
    (findProperty("runeSources") as String?)?.let { sourceSets["main"].kotlin.directories.add(it) }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Local test build: signed with the debug key so it installs directly.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    packaging {
        // Extract native libraries so CrispASR can be opened by path.
        jniLibs { useLegacyPackaging = true }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":keyboard"))
}
