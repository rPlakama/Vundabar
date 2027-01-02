# Vundabar Mobile R8 / ProGuard rules.
-keepattributes *Annotation*, Signature, InnerClasses, EnclosingMethod, RuntimeVisibleAnnotations, RuntimeVisibleParameterAnnotations

# Wire DTOs (kotlinx.serialization), credentials store, sync bridge and API interface.
-keep class dev.vundabar.mobile.core.network.dto.** { *; }
-keep class dev.vundabar.mobile.core.auth.** { *; }
-keep class dev.vundabar.mobile.core.sync.** { *; }
-keep class dev.vundabar.mobile.core.rust.** { *; }
-keep interface dev.vundabar.mobile.core.network.VundabarApi { *; }
-keep class dev.vundabar.mobile.core.network.VundabarApi { *; }

# Kotlinx Serialization
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class dev.vundabar.mobile.**$$serializer { *; }
-keepclassmembers class dev.vundabar.mobile.** {
    *** Companion;
}
-keepclasseswithmembers class dev.vundabar.mobile.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Android JobScheduler replay service must be instantiable by the system.
-keep class dev.vundabar.mobile.core.sync.ProgressSyncJobService { *; }

# Suppress benign third-party warnings under R8 full mode
-dontwarn okhttp3.**
-dontwarn okio.**
-dontwarn org.jsoup.**
-dontwarn retrofit2.**
-dontwarn javax.annotation.**
-dontwarn org.codehaus.mojo.animal_sniffer.**
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**
-dontwarn com.google.zxing.**
