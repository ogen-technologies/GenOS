# JNI resolves these methods by their stable class and method names.
-keep,allowoptimization class com.ogentechnologies.gencypher.v3.GenCypherV3Native {
    native <methods>;
}

# Public exceptions and DTOs are intentionally stable across the v3 Android API.
-keepnames class com.ogentechnologies.gencypher.v3.GenCypherV3Exception
-keepnames class com.ogentechnologies.gencypher.v3.GenCypherV3FileStats
-keepnames class com.ogentechnologies.gencypher.v3.GenCypherV3WrappedKey
