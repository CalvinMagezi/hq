pluginManagement {
    plugins {
        id("androidx.baselineprofile") version "1.6.0-alpha04"
    }
    repositories {
        google()
        // Google's copy of Maven Central, first: Maven Central turns away busy build machines (429).
        maven("https://maven-central.storage-download.googleapis.com/maven2")
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        maven("https://maven-central.storage-download.googleapis.com/maven2")
        mavenCentral()
        // sherpa-onnx publishes its Android library here and nowhere else; nothing else may resolve from it.
        maven("https://jitpack.io") {
            content { includeGroup("com.github.k2-fsa.sherpa-onnx") }
        }
    }
}
rootProject.name = "agenthq-android"
include(":app")
include(":home")
include(":keys")
include(":engine")
include(":lexicon")
include(":baselineprofile")
include(":lint-checks")
