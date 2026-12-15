# Keep UniFFI JNA bindings and Kotodama FFI entrypoints intact if R8 is enabled later.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class uniffi.kotodama_ffi.** { *; }
