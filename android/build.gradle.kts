import org.gradle.process.ExecOperations
import javax.inject.Inject

buildscript {
    // The one that comes with the Android plugin is older than Compose wants it.
    dependencies { classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.5.0") }
}
plugins {
    id("com.android.application") version "9.5.3"
    id("org.jetbrains.kotlin.plugin.compose") version "2.5.0"
}

val oldest = 29
/** Those that the Rust half is built for. The emulator on a PC wants the second one. */
val processors = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")
/** What Git says, or nothing if this isn't a checkout. */
fun git(vararg words: String) = providers.exec {
    commandLine("git", *words)
    isIgnoreExitValue = true
}.standardOutput.asText.map { it.trim() }

android {
    namespace = "io.github.unayung.omaportal"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    ndkVersion = "30.0.16248370"
    defaultConfig {
        applicationId = "io.github.unayung.omaportal"
        minSdk = oldest
        targetSdk = 37
        // Libraries of others are there for more, but the app would only crash on those.
        ndk { abiFilters += processors.keys }
        val workspace = file("../Cargo.toml").readText()
        versionName = Regex("^version = \"(.+)\"$", RegexOption.MULTILINE).find(workspace)!!.groupValues[1]
        versionCode = git("rev-list", "--count", "HEAD").get().toIntOrNull() ?: 1
        val commit = git("rev-parse", "--short", "HEAD").get().ifEmpty { "unknown" }
        buildConfigField("String", "COMMIT", "\"$commit\"")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildFeatures {
        buildConfig = true
        compose = true
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
}

/** The Rust half for one kind of processor. */
abstract class Cargo @Inject constructor(private val run: ExecOperations) : DefaultTask() {
    @get:Input abstract val targets: MapProperty<String, String>
    @get:Input abstract val oldest: Property<Int>
    @get:Internal abstract val ndk: DirectoryProperty
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val built: DirectoryProperty
    @get:OutputDirectory abstract val libraries: DirectoryProperty

    // Cargo knows best what has changed.
    init { outputs.upToDateWhen { false } }

    @TaskAction fun build() {
        val tools = ndk.get().dir("toolchains/llvm/prebuilt").asFile.listFiles()!!.single().resolve("bin")
        run.exec {
            workingDir = workspace.get().asFile
            commandLine("cargo", "build", "--release", "--locked", "-p", "omaportal-android", "--target-dir", built.get().asFile.path)
            for (target in targets.get().values) {
                args("--target", target)
                val name = target.replace('-', '_')
                val clang = "$tools/$target${oldest.get()}-clang"
                environment("CC_$name", clang)
                environment("AR_$name", "$tools/llvm-ar")
                environment("CARGO_TARGET_${name.uppercase()}_LINKER", clang)
            }
        }
        for ((abi, target) in targets.get()) {
            val library = "libomaportal_android.so"
            built.get().file("$target/release/$library").asFile.copyTo(libraries.get().file("$abi/$library").asFile, overwrite = true)
        }
    }
}

androidComponents {
    onVariants { variant ->
        val cargo = tasks.register<Cargo>("cargo${variant.name.replaceFirstChar { it.uppercase() }}") {
            targets = processors
            oldest = project.extensions.getByType<com.android.build.api.dsl.ApplicationExtension>().defaultConfig.minSdk!!
            ndk = sdkComponents.ndkDirectory
            workspace = layout.projectDirectory.dir("..")
            built = layout.buildDirectory.dir("cargo")
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargo, Cargo::libraries)
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test.uiautomator:uiautomator:2.4.1")
}
