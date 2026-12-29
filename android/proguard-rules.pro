# Rust calls these by their names.
-keep interface io.github.unayung.omaportal.Listener { *; }
-keepclassmembers class * implements io.github.unayung.omaportal.Listener { void hear(int, long, long, long, byte[]); }
