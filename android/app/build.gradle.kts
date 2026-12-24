import org.gradle.process.ExecOperations
import javax.inject.Inject

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

// The version every part of Glass shares (Cargo.toml).
val glassVersion = providers.fileContents(rootProject.layout.projectDirectory.file("../Cargo.toml")).asText
    .map { Regex("""\[workspace\.package][^\[]*?\nversion = "([^"]+)"""").find(it)!!.groupValues[1] }
val glassAbis = providers.gradleProperty("glass.abis").map { it.split(",") }

android {
    namespace = "dev.glassdesk.app"
    compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }
    ndkVersion = "27.1.12297006"

    defaultConfig {
        applicationId = "dev.glassdesk.app"
        minSdk = 28
        targetSdk = 37
        versionName = glassVersion.get()
        // 0.24.3 is 2403: each release is above the one before.
        versionCode = glassVersion.get().split(".").fold(0) { n, part -> n * 100 + part.toInt() }
        // Accounts and remote access. Another one (glass config relay): -Pglass.base=https://…
        buildConfigField("String", "BASE", "\"${providers.gradleProperty("glass.base").getOrElse("https://glassdesk.dev")}\"")
    }

    // The release key, from the environment; without it a release build comes out unsigned.
    val keystore = providers.environmentVariable("GLASS_ANDROID_KEYSTORE").orNull
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = providers.environmentVariable("GLASS_ANDROID_KEYSTORE_PASSWORD").get()
                keyAlias = providers.environmentVariable("GLASS_ANDROID_KEY_ALIAS").getOrElse("glass")
                keyPassword = storePassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            signingConfig = signingConfigs.findByName("release")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint {
        warningsAsErrors = true
        // New versions of things come out all the time; that isn't this change's problem.
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
    }
}

/** Builds crates/glass-android with cargo-ndk, always optimized: it moves the video. */
abstract class CargoNdk @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val minSdk: Property<Int>
    @get:Internal abstract val repo: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:OutputDirectory abstract val output: DirectoryProperty

    @TaskAction
    fun build() {
        output.get().asFile.deleteRecursively()
        exec.exec {
            workingDir(repo)
            environment("ANDROID_NDK_HOME", ndk.get().asFile.path)
            // Android 15 devices with 16 KB pages only load libraries laid out for them.
            environment("RUSTFLAGS", "-C link-arg=-Wl,-z,max-page-size=16384")
            commandLine(
                listOf("cargo", "ndk") + abis.get().flatMap { listOf("-t", it) } +
                    listOf("-P", minSdk.get().toString(), "-o", output.get().asFile.path, "build", "--release", "-p", "glass-android", "--locked"),
            )
        }
    }
}

androidComponents {
    val cargo = tasks.register<CargoNdk>("cargoNdk") {
        abis = glassAbis
        minSdk = 28
        repo = rootProject.layout.projectDirectory.dir("..")
        ndk = sdkComponents.ndkDirectory
        // Cargo knows best whether anything changed.
        outputs.upToDateWhen { false }
    }
    onVariants { it.sources.jniLibs?.addGeneratedSourceDirectory(cargo, CargoNdk::output) }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.browser)
    implementation(libs.androidx.core)
    implementation(libs.androidx.credentials)
    // Passkeys before Android 14, which has them itself.
    implementation(libs.androidx.credentials.play)
    implementation(libs.androidx.fragment)
    implementation(libs.androidx.lifecycle.compose)
    implementation(libs.androidx.lifecycle.viewmodel)
    implementation(libs.zxing)
    testImplementation(libs.junit)
    testImplementation(libs.json)
}
