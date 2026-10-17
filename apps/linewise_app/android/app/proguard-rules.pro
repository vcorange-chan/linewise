# Rust JNI looks these names/method descriptors up dynamically. C++ exports
# include their exact class names. A release shrinker must retain both sides.
-keep class dev.linewise.media.NativeStageRunner { *; }
-keep class dev.linewise.media.LocalWhisper { *; }
-keep class dev.linewise.media.LocalWhisperSession { *; }
