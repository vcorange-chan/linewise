# Rust JNI looks these names/method descriptors up dynamically. C++ exports
# include their exact class names. A release shrinker must retain both sides.
-keep class dev.linewise.media.NativeStageRunner { *; }
-keep class dev.linewise.media.LocalWhisper { *; }
-keep class dev.linewise.media.LocalWhisperSession { *; }
-keep class dev.linewise.media.LocalCtc { *; }
# The pinned AAR JNI resolves these class/member names dynamically.
-keep class ai.onnxruntime.** { *; }
