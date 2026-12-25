plugins {
    id("com.android.library") version "9.3.2" apply false
}

buildscript {
    configurations.all { resolutionStrategy.activateDependencyLocking() }
}

group = "com.ogentechnologies"
version = "5.0.0"
