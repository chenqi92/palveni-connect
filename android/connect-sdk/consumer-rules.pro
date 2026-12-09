# JNA native bridge used by UniFFI Kotlin bindings
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**

# UniFFI generated FFI structures & callbacks
-keep class uniffi.palveni_connect_ffi.** { *; }
