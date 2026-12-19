plugins {
    id("com.android.test")
    id("org.jetbrains.kotlin.android")
    id("androidx.baselineprofile")
}

val homeApplicationId = providers.gradleProperty("hq.homeId").getOrElse("online.agenthq.home")

android {
    namespace = "online.agenthq.home.baselineprofile"
    compileSdk = 36
    targetProjectPath = ":home"

    defaultConfig {
        minSdk = 28
        targetSdk = 35
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        testInstrumentationRunnerArguments["homeApplicationId"] = homeApplicationId
        manifestPlaceholders["homeApplicationId"] = homeApplicationId
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
}

dependencies {
    implementation("androidx.benchmark:benchmark-macro-junit4:1.6.0-alpha04")
    implementation("androidx.test.ext:junit:1.2.1")
    implementation("androidx.test:runner:1.7.0")
    implementation("androidx.test.uiautomator:uiautomator:2.4.0")
}

// Guard the APK against permissions introduced by benchmark dependencies.
androidComponents.onVariants { variant ->
    val name = variant.name.replaceFirstChar { it.uppercase() }
    tasks.matching { it.name == "process${name}Manifest" }.configureEach {
        doLast {
            val manifest = outputs.files.asFileTree.matching { include("**/AndroidManifest.xml") }.singleFile
            val text = manifest.readText()
            check(!Regex("<uses-permission\\b").containsMatchIn(text)) {
                "The baseline profile test APK must not request permissions"
            }
        }
    }
}
