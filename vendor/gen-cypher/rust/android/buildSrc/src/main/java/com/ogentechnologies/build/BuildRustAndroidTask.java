package com.ogentechnologies.build;

import java.io.File;
import javax.inject.Inject;
import org.gradle.api.DefaultTask;
import org.gradle.api.file.ConfigurableFileCollection;
import org.gradle.api.file.DirectoryProperty;
import org.gradle.api.file.FileSystemOperations;
import org.gradle.api.file.RegularFileProperty;
import org.gradle.api.provider.Property;
import org.gradle.api.tasks.Input;
import org.gradle.api.tasks.InputFile;
import org.gradle.api.tasks.InputFiles;
import org.gradle.api.tasks.Internal;
import org.gradle.api.tasks.OutputDirectory;
import org.gradle.api.tasks.PathSensitive;
import org.gradle.api.tasks.PathSensitivity;
import org.gradle.api.tasks.TaskAction;
import org.gradle.process.ExecOperations;

/** Configuration-cache-safe bridge between Android Gradle Plugin and the Rust NDK build. */
public abstract class BuildRustAndroidTask extends DefaultTask {
    @InputFiles
    @PathSensitive(PathSensitivity.RELATIVE)
    public abstract ConfigurableFileCollection getRustSources();

    @InputFile
    @PathSensitive(PathSensitivity.RELATIVE)
    public abstract RegularFileProperty getBuildScriptFile();

    @Input
    public abstract Property<String> getNdkVersion();

    @Input
    public abstract Property<String> getAndroidApiLevel();

    @Input
    public abstract Property<String> getAbis();

    @Internal
    public abstract DirectoryProperty getWorkingDirectory();

    @OutputDirectory
    public abstract DirectoryProperty getOutputDirectory();

    @Inject
    protected abstract ExecOperations getExecOperations();

    @Inject
    protected abstract FileSystemOperations getFileSystemOperations();

    @TaskAction
    public void build() {
        File output = getOutputDirectory().get().getAsFile();
        getFileSystemOperations().delete(spec -> spec.delete(output));
        getExecOperations().exec(spec -> {
            spec.setWorkingDir(getWorkingDirectory().get().getAsFile());
            spec.environment("GEN_CYPHER_NDK_VERSION", getNdkVersion().get());
            spec.environment("GEN_CYPHER_ANDROID_API", getAndroidApiLevel().get());
            spec.environment("GEN_CYPHER_ANDROID_ABIS", getAbis().get().replace(',', ' '));
            spec.commandLine(
                "bash",
                getBuildScriptFile().get().getAsFile().getAbsolutePath(),
                output.getAbsolutePath()
            );
        }).assertNormalExitValue();
    }
}
