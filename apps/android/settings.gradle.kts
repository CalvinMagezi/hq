pluginManagement {
    plugins {
        id("androidx.baselineprofile") version "1.6.0-alpha04"
    }
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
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
