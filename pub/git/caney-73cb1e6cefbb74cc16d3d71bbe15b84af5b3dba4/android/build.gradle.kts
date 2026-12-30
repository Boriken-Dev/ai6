group = "dev.boriken.caney"
version = "1.0"

plugins {
    id("com.android.library")
}

android {
    namespace = "dev.boriken.caney"
    compileSdk = flutter.compileSdkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        minSdk = flutter.minSdkVersion
    }
}
