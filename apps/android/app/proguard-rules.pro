# R8 rules for the release build. Debug builds and the unit tests are not shrunk.

# Shrink and optimise, but keep every class, method and field name. Field reports reach us as log
# lines and copied details, never through a crash service with a mapping file, so a stack trace has
# to read as it is. Renaming would save little beside removing unused code.
-dontobfuscate
-keepattributes SourceFile,LineNumberTable

# sherpa-onnx's native library reads and fills its Kotlin config and result classes through JNI by
# class and field name (OnlineRecognizerConfig, OnlineRecognizerResult and the rest). R8 cannot see
# those uses, so it would strip fields only native code reads. Keep the whole package.
-keep class com.k2fsa.sherpa.onnx.** { *; }
# Its voice calls this one back by name and signature.
-keep class example.hq.spike.talk.GoOn { *; }

# commons-compress (unpacking the speech model) links optional codecs it loads only when present:
# XZ, Zstandard, Brotli, LZMA and ASM for pack200. The app uses bzip2 and tar, which are built in.
-dontwarn org.tukaani.xz.**
-dontwarn com.github.luben.zstd.**
-dontwarn org.brotli.dec.**
-dontwarn org.objectweb.asm.**
-dontwarn org.osgi.framework.**
