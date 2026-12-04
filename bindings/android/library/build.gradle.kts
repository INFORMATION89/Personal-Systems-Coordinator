plugins {
    id("com.android.library")
}

val nativeOutput = providers.gradleProperty("pscNativeDir")
    .orElse(rootProject.layout.buildDirectory.dir("psc-native").map { it.asFile.absolutePath })

android {
    namespace = "org.psc.android"
    compileSdk = 37

    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

androidComponents.onVariants { variant ->
    val output = nativeOutput.get()
    checkNotNull(variant.sources.kotlin).addStaticSourceDirectory(file(output).resolve("kotlin").path)
    checkNotNull(variant.sources.jniLibs).addStaticSourceDirectory(file(output).resolve("jniLibs").path)
}

val verifyNativeInputs by tasks.registering {
    val required = listOf(
        "kotlin/uniffi/psc_ffi/psc_ffi.kt",
        "jniLibs/arm64-v8a/libpsc_ffi.so",
        "jniLibs/x86_64/libpsc_ffi.so",
    )
    val buildInputs = nativeOutput.map { path -> required.map { file(path).resolve(it) } }
    inputs.files(buildInputs)
    doLast {
        check(buildInputs.get().all { it.isFile && it.length() > 0 }) {
            "Run bindings/android/build-native.sh before building the Android package."
        }
    }
}

tasks.named("preBuild") { dependsOn(verifyNativeInputs) }

dependencies {
    api("net.java.dev.jna:jna:5.18.1@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("androidx.browser:browser:1.9.0")
}
