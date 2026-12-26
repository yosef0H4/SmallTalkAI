buildscript {
    // Newer than the Kotlin inside the Android plugin: the keyboard's serialization plugin has to match it.
    dependencies { classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.4.20") }
}
plugins {
    id("com.android.application") version "9.5.3" apply false
    id("com.android.library") version "9.5.3" apply false
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.20" apply false
}
