-keep class ai.smalltalk.android.Native { native <methods>; }
# Called from Rust.
-keep class ai.smalltalk.android.SettingsHost { java.lang.String call(java.lang.String, java.lang.String); }
# The window toolkit's own rules.
-keep class dev.rune.** { *; }
-dontwarn org.jetbrains.annotations.**
