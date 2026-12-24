import com.android.build.api.artifact.SingleArtifact

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val releaseKeystore = providers.environmentVariable("HQ_RELEASE_KEYSTORE")
val releaseKeystorePassword = providers.environmentVariable("HQ_RELEASE_KEYSTORE_PASSWORD")
val releaseKeyAlias = providers.environmentVariable("HQ_RELEASE_KEY_ALIAS")

android {
    namespace = "online.agenthq.keys"
    compileSdk = 36

    defaultConfig {
        applicationId = providers.gradleProperty("hq.keysId").getOrElse("online.agenthq.keys")
        minSdk = 26
        targetSdk = 35
        versionCode = providers.gradleProperty("hq.versionCode").map(String::toInt).getOrElse(1)
        versionName = providers.gradleProperty("hq.versionName").getOrElse("dev")
    }

    signingConfigs {
        create("release") {
            releaseKeystore.orNull?.let { storeFile = file(it) }
            storePassword = releaseKeystorePassword.orNull
            keyAlias = releaseKeyAlias.orNull
            keyPassword = releaseKeystorePassword.orNull
            enableV1Signing = true
            enableV2Signing = true
            enableV3Signing = true
        }
    }
    buildTypes {
        release {
            isDebuggable = false
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (releaseKeystore.isPresent) signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
    lint { abortOnError = true }
    testOptions {
        unitTests.isIncludeAndroidResources = true
        // The Android images the tests run on come from Google's copy of Maven Central, which turns away busy build machines (see :app).
        unitTests.all { it.systemProperty("robolectric.dependency.repo.url", "https://maven-central.storage-download.googleapis.com/maven2") }
    }
}

kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
}

dependencies {
    implementation(project(":lexicon"))
    implementation(platform("androidx.compose:compose-bom:2026.03.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.activity:activity-compose:1.12.3")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.17")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

// A library can pull INTERNET in through its own manifest, so the merged manifest is what gets checked.
androidComponents.onVariants { variant ->
    val name = variant.name.replaceFirstChar { it.uppercase() }
    val check = tasks.register("check${name}NoNetwork") {
        val manifest = variant.artifacts.get(SingleArtifact.MERGED_MANIFEST)
        inputs.file(manifest)
        doLast {
            val text = manifest.get().asFile.readText()
            val network = Regex("android\\.permission\\.(INTERNET|ACCESS_NETWORK_STATE|ACCESS_WIFI_STATE|CHANGE_NETWORK_STATE|CHANGE_WIFI_STATE|CHANGE_WIFI_MULTICAST_STATE)")
                .findAll(text).map { it.value }.toSet()
            if (network.isNotEmpty()) throw GradleException("HQ Keys must not use the network, but its merged manifest asks for ${network.joinToString()}")
        }
    }
    tasks.matching { it.name == "assemble$name" }.configureEach { dependsOn(check) }
}
