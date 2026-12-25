import com.ogentechnologies.build.BuildRustAndroidTask

plugins {
    id("com.android.library")
    id("maven-publish")
}

group = "com.ogentechnologies"
version = "5.0.0"

dependencyLocking { lockAllConfigurations() }

val ndkVersionPinned = providers.gradleProperty("genCypherNdkVersion").get()
val androidApi = providers.gradleProperty("genCypherAndroidApi").get()
val androidAbis = providers.gradleProperty("genCypherAndroidAbis").get()
val rustRoot = rootProject.projectDir.parentFile
val rustJniLibs = layout.buildDirectory.dir("generated/rustJniLibs")

android {
    namespace = "com.ogentechnologies.gencypher.v3"
    compileSdk = 37
    ndkVersion = ndkVersionPinned

    defaultConfig {
        minSdk = 24
        consumerProguardFiles("consumer-rules.pro")
        ndk {
            abiFilters += androidAbis.split(',').map(String::trim).filter(String::isNotEmpty)
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    lint {
        abortOnError = true
        warningsAsErrors = true
        // AGP 9.3.2 is intentionally paired with its verified Gradle 9.5.1 toolchain.
        disable += "AndroidGradlePluginVersion"
        // ABI filters are configurable; the pinned default includes both x86 and x86_64.
        disable += "ChromeOsAbiSupport"
    }

    publishing {
        singleVariant("release") {
            withSourcesJar()
        }
    }
}

val buildRustAndroid by tasks.registering(BuildRustAndroidTask::class) {
    group = "build"
    description = "Cross-compiles the hardened Rust JNI library for every configured Android ABI."
    workingDirectory.set(rootProject.layout.projectDirectory)
    buildScriptFile.set(rootProject.layout.projectDirectory.file("scripts/build-rust-android.sh"))
    rustSources.from(
        fileTree(rustRoot) {
            include("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "src/**/*.rs")
            include("android/native/Cargo.toml")
            include("android/native/src/**/*.rs", "android/scripts/**/*.sh")
        },
    )
    ndkVersion.set(ndkVersionPinned)
    androidApiLevel.set(androidApi)
    abis.set(androidAbis)
    outputDirectory.set(rustJniLibs)
}

androidComponents {
    onVariants(selector().all()) { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(
            buildRustAndroid,
            { task -> task.outputDirectory },
        )
    }
}

publishing {
    publications {
        register<MavenPublication>("release") {
            groupId = project.group.toString()
            artifactId = "gen-cypher-android"
            version = project.version.toString()
            afterEvaluate {
                from(components["release"])
            }
            pom {
                name.set("Gen Cypher Android — XGEN V3")
                description.set("Hardened Kotlin/JNI distribution of the XGEN V3 suite 0x0305 Rust core")
                licenses {
                    license {
                        name.set("ISC License")
                    }
                }
            }
        }
    }
}
