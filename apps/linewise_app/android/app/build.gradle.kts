plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

// Explicit development package for one Profile-only resource diagnostic.
// Default/Release builds retain the product application ID and signing rules.
val cloudMemoryPackage = providers.gradleProperty("linewiseCloudMemoryPackage").orNull
if (cloudMemoryPackage != null) {
    require(cloudMemoryPackage == "dev.linewise.linewise_app.cloudmemory") {
        "Unknown cloud-memory diagnostic package"
    }
    require(gradle.startParameter.taskNames.isNotEmpty() &&
        gradle.startParameter.taskNames.all { it.substringAfterLast(':') == "assembleProfile" }) {
        "The cloud-memory application ID is only allowed for explicit assembleProfile"
    }
}

android {
    namespace = "dev.linewise.linewise_app"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        // TODO: Specify your own unique Application ID (https://developer.android.com/studio/build/application-id.html).
        applicationId = cloudMemoryPackage ?: "dev.linewise.linewise_app"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        testInstrumentationRunner = "dev.linewise.media.MediaDecoderInstrumentation"

        // Cargokit also builds emulator libraries for debug. Advertise only the
        // ABIs whose Flutter engine is included, otherwise Android can install
        // an arm64-engine APK as x64 and fail while loading libflutter.so.
        val flutterTargets = providers.gradleProperty("target-platform")
            .orElse("android-arm,android-arm64,android-x64").get().split(",")
        ndk {
            // Flutter seeds all supported ABIs before this block. Adding alone
            // leaves unsupported engines advertised through third-party JNI.
            abiFilters.clear()
            abiFilters += flutterTargets.map { target ->
                when (target.trim()) {
                    "android-arm" -> "armeabi-v7a"
                    "android-arm64" -> "arm64-v8a"
                    "android-x64" -> "x86_64"
                    else -> error("Unsupported Flutter Android target: $target")
                }
            }
        }
    }

    sourceSets {
        getByName("main").java.srcDir("../../../../crates/linewise-media/android/src/main/kotlin")
        getByName("main").jniLibs.srcDir("../../../../target/media-android-jniLibs")
        getByName("main").assets.srcDir("../../../../crates/linewise-media/android/licenses")
        getByName("main").assets.srcDir("../../../../crates/linewise-media/notices")
        getByName("androidTest").java.srcDir("../../../../crates/linewise-media/android/src/androidTest/kotlin")
        getByName("androidTest").assets.srcDir("../../../../crates/linewise-media/android/src/androidTest/assets")
    }

    packaging {
        jniLibs {
            // ctcRuntime verifies the official AAR bytes before loading. AGP's
            // strip step rewrites even an already-stripped ELF's string table.
            keepDebugSymbols += setOf("**/libonnxruntime.so", "**/libonnxruntime4j_jni.so")
        }
    }

    buildTypes {
        release {
            proguardFile("proguard-rules.pro")
            // TODO: Add your own signing config for the release build.
            // Signing with the debug keys for now, so `flutter run --release` works.
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}

dependencies {
    // Runtime only. Models remain explicitly user-selected local files.
    implementation("com.microsoft.onnxruntime:onnxruntime-android:1.22.0")
}
