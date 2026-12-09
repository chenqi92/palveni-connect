import java.util.Base64

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    `maven-publish`
    signing
}

fun readWorkspaceVersion(): String {
    val override = providers.gradleProperty("palveniVersion").orNull?.trim()
    if (!override.isNullOrEmpty()) return override
    val cargoToml = rootProject.file("../Cargo.toml")
    if (cargoToml.exists()) {
        val match = Regex("""\[workspace\.package][\s\S]*?\nversion\s*=\s*"([^"]+)"""").find(cargoToml.readText())
        if (match != null) return match.groupValues[1]
    }
    return "0.2.8"
}

val sdkVersion = readWorkspaceVersion()
val sdkGroupId = providers.gradleProperty("mavenGroupId").orNull?.trim()?.takeIf { it.isNotEmpty() }
    ?: System.getenv("MAVEN_GROUP_ID")?.trim()?.takeIf { it.isNotEmpty() }
    ?: "com.kkape"
val sdkArtifactId = providers.gradleProperty("mavenArtifactId").orNull?.trim()?.takeIf { it.isNotEmpty() }
    ?: System.getenv("MAVEN_ARTIFACT_ID")?.trim()?.takeIf { it.isNotEmpty() }
    ?: "palveni-connect-android"

android {
    namespace = "com.palveni.connect"
    compileSdk = 35

    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }

    publishing {
        singleVariant("release") {
            withSourcesJar()
            withJavadocJar()
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    api("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("net.java.dev.jna:jna:5.15.0@aar")
    implementation("androidx.annotation:annotation:1.9.1")

    testImplementation("junit:junit:4.13.2")
}

fun decodeGpgPrivateKey(raw: String?): String? {
    val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    if (trimmed.startsWith("-----BEGIN")) return trimmed
    return runCatching {
        String(Base64.getMimeDecoder().decode(trimmed), Charsets.UTF_8)
    }.getOrNull()
}

afterEvaluate {
    publishing {
        publications {
            create<MavenPublication>("release") {
                from(components["release"])
                groupId = sdkGroupId
                artifactId = sdkArtifactId
                version = sdkVersion

                pom {
                    name.set("Palveni Connect Android SDK")
                    description.set("Android client SDK for opening encrypted QUIC tunnels to Palveni Connect home nodes")
                    url.set("https://github.com/chenqi92/palveni-connect")

                    licenses {
                        license {
                            name.set("Mozilla Public License 2.0")
                            url.set("https://www.mozilla.org/MPL/2.0/")
                        }
                    }

                    developers {
                        developer {
                            id.set("chenqi92")
                            name.set("chenqi92")
                            email.set("hi@kkape.com")
                        }
                    }

                    scm {
                        connection.set("scm:git:git://github.com/chenqi92/palveni-connect.git")
                        developerConnection.set("scm:git:ssh://github.com:chenqi92/palveni-connect.git")
                        url.set("https://github.com/chenqi92/palveni-connect/tree/main")
                    }
                }
            }
        }

        repositories {
            maven {
                name = "Staging"
                url = uri(layout.buildDirectory.dir("staging-deploy"))
            }
            maven {
                name = "GitHubPackages"
                val repoSlug = System.getenv("GITHUB_REPOSITORY")?.takeIf { it.isNotBlank() }
                    ?: "chenqi92/palveni-connect"
                url = uri("https://maven.pkg.github.com/$repoSlug")
                credentials {
                    username = System.getenv("GITHUB_ACTOR") ?: ""
                    password = System.getenv("GITHUB_TOKEN") ?: ""
                }
            }
        }
    }

    val gpgArmor = decodeGpgPrivateKey(System.getenv("GPG_PRIVATE_KEY"))
    val gpgPassphrase = System.getenv("GPG_PASSPHRASE") ?: ""
    if (!gpgArmor.isNullOrBlank()) {
        signing {
            useInMemoryPgpKeys(gpgArmor, gpgPassphrase)
            sign(publishing.publications["release"])
        }
    }
}
