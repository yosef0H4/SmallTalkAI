-keep class ai.smalltalk.android.Native { native <methods>; }
-keep class ai.smalltalk.android.Native$Letters { int wide(java.lang.String); }
-keepclassmembers class * implements ai.smalltalk.android.Native$Letters { int wide(java.lang.String); }
# Called from Rust.
-keep class ai.smalltalk.android.SettingsHost { java.lang.String call(java.lang.String, java.lang.String); }
# The window toolkit's own rules.
-keep class dev.rune.** { *; }
-dontwarn org.jetbrains.annotations.**
