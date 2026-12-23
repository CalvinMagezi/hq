plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

// The English word list and the lookups over it, shared by HQ Keys and the app. No dependencies and no permissions: HQ Keys
// must stay unable to use the network, and nothing here gives it a way to.
android {
    namespace = "online.agenthq.lexicon"
    compileSdk = 36

    defaultConfig { minSdk = 26 }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint { abortOnError = true }
}

kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
}

dependencies {
    testImplementation("junit:junit:4.13.2")
}
