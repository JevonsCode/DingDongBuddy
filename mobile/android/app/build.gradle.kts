plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    // Same id as the Kotlin prototype, so a debug build upgrades it in place.
    namespace = "com.dingdongbuddy.companion"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        // flutter_local_notifications needs java.time on older devices.
        isCoreLibraryDesugaringEnabled = true
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "com.dingdongbuddy.companion"
        minSdk = 26
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        manifestPlaceholders["appLabel"] = "DingDong"
        // `-PdingdongAcceptance=true` builds a side-by-side test install
        // ("DingDong 验收") that leaves an installed copy and its pairings
        // untouched, e.g. when that copy was signed on another computer.
        if (project.findProperty("dingdongPreview") == "true") {
            // A trial must coexist with both the regular and acceptance apps.
            applicationIdSuffix = ".preview"
            manifestPlaceholders["appLabel"] = "DingDong 预览"
        } else if (project.findProperty("dingdongAcceptance") == "true") {
            applicationIdSuffix = ".acceptance"
            manifestPlaceholders["appLabel"] = "DingDong 验收"
        }
    }

    buildTypes {
        release {
            // Release signing is not configured yet; see
            // docs/product/android-companion.md ("What blocks a release").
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
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.1.5")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
}
