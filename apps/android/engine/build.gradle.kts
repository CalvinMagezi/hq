plugins {
    id("com.android.application")
}

// The hq binary and the built web app are inputs, as for :app (-Phq.bin=, -Phq.web=). A debug build without
// them assembles an empty package, which is enough to check the module; a release build needs both. It comes out
// unsigned, as every release APK does: scripts/release/android-sign.sh signs it in a job that builds nothing.
val hqBin = providers.gradleProperty("hq.bin")
val webDir = providers.gradleProperty("hq.web")
val generated = layout.buildDirectory.dir("generated/hq")

gradle.taskGraph.whenReady {
    if (allTasks.any { it.path == ":engine:packageRelease" }) {
        val missing = listOf("hq.bin" to hqBin, "hq.web" to webDir).filter { (_, v) -> v.orNull?.let { File(it).exists() } != true }.map { "-P${it.first}" }
        if (missing.isNotEmpty()) throw GradleException("A release engine needs hq and the web app: ${missing.joinToString()} is missing")
    }
}

val prepareHq = tasks.register<Sync>("prepareHq") {
    into(generated)
    hqBin.orNull?.let { path -> from(path) { into("jniLibs/arm64-v8a"); rename { "libhq.so" } } }
    webDir.orNull?.let { path -> from(path) { into("assets/web") } }
}
tasks.named("preBuild") { dependsOn(prepareHq) }

android {
    namespace = "online.agenthq.engine"
    compileSdk = 36

    defaultConfig {
        // Fixed for good, like the app's id: the app looks for exactly this package, signed by its own key.
        applicationId = providers.gradleProperty("hq.engineId").getOrElse("online.agenthq.engine")
        minSdk = 26
        targetSdk = 35
        versionCode = providers.gradleProperty("hq.versionCode").map(String::toInt).getOrElse(1)
        versionName = providers.gradleProperty("hq.versionName").getOrElse("dev")
        ndk { abiFilters += "arm64-v8a" }
    }

    buildTypes {
        release {
            isDebuggable = false
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDir(generated.map { it.dir("jniLibs") })
            assets.srcDir(generated.map { it.dir("assets") })
        }
    }

    // Keep every file of the web build, as :app does.
    androidResources { ignoreAssetsPattern = "!.svn:!.git" }

    packaging {
        jniLibs {
            // hq is run from this package's native library folder, so it must be unpacked on install and left
            // alone by the strip step.
            useLegacyPackaging = true
            keepDebugSymbols += "**/libhq.so"
        }
    }

    lint { abortOnError = true }
}
