# Rust 按固定的 Kotlin 命名空间查找构造函数、访问器和私有回调。
# 分发包只改变 applicationId，JNI 名称仍带 debug。
-keep class io.github.rene.chimera.debug.mobileport.** { *; }
-keep class io.github.rene.chimera.debug.composition.** { *; }
-keep class io.github.rene.chimera.debug.MainActivity { *; }
-keep class io.github.rene.chimera.debug.AndroidFileHost { *; }
-keep class io.github.rene.chimera.debug.AndroidBookFiles { *; }
-keep class io.github.rene.chimera.debug.BookSelection { *; }
-keep class io.github.rene.chimera.debug.BookFdNative { *; }

# 同时保留静态 JNI 导出及 RegisterNatives 使用的签名类型。
-keepclasseswithmembers,includedescriptorclasses class io.github.rene.chimera.debug.** {
    native <methods>;
}
