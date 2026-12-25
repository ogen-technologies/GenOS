"""Compile a resolved BSP using shared OS/userspace sources and bounded caches."""
import fcntl
import os
import subprocess
from .catalog import ROOT
from .artifacts import publish


def build(recipe, lint=False):
    recipe.device.require_buildable()
    recipe.cache.mkdir(parents=True, exist_ok=True)
    with (recipe.cache / ".display-build.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        from . import release_build
        provenance = release_build.inputs(recipe) if not lint else None
        cargo = os.environ.get("CARGO", "cargo")
        target = recipe.device.kernel.target
        common = ["--locked", "--offline", "--release", "--target", target]
        user_target = ROOT / "target" / "user"
        user = ["-p", "gen-user-demo", "-p", "gen-user-builtin", "-p", "gen-project-runner", "--target-dir", str(user_target)] + common
        user_env=dict(os.environ)
        if recipe.device.architecture=="x86_64":user_env["RUSTFLAGS"]='-C relocation-model=static -C opt-level=s'
        subprocess.run([cargo, "build"] + user, cwd=ROOT,env=user_env,check=True)
        env = dict(os.environ, RUSTFLAGS='--cfg getrandom_backend="custom" --cfg sha2_backend="soft"',
                   GEN_OS_USER_ELF=str(user_target / target / "release" / "gen-user-demo"),
                   GEN_OS_APPS_ELF=str(user_target / target / "release" / "gen-user-builtin"),
                   GEN_OS_PROJECT_ELF=str(user_target / target / "release" / "gen-project-runner"),
                   GEN_OS_DEVICE=recipe.device.id, GEN_OS_DEVICE_VARIANT=recipe.variant.name)
        if recipe.device.architecture=="x86_64":env["RUSTFLAGS"]+=' -C relocation-model=static --cfg aes_force_soft --cfg polyval_force_soft --cfg chacha20_force_soft'
        if recipe.device.id=='qemu-x86-64-uefi' and recipe.variant.name in ('inference-preview','inference-2b-preview','inference-avx2-preview'):
            from .pc_inference import capsule
            env['GEN_OS_INFERENCE_ELF']=str(capsule(recipe.variant.name))
        from . import project_bindings
        env['GEN_OS_PROJECT_BINDINGS_IDENTITY'] = project_bindings.fingerprint(os.environ.get('GEN_OS_PROJECT_BINDINGS'))
        env.update(recipe.display.environment())
        selected = (recipe.device.kernel.feature, *recipe.variant.features, *recipe.features)
        kernel = (["-p", "gen-kernel", "--target-dir", str(recipe.cache), "--no-default-features",
                   "--features", ",".join(selected)] + common)
        if lint:
            subprocess.run([cargo, "clippy"] + user + ["--", "-D", "warnings"], cwd=ROOT, env=env, check=True)
            subprocess.run([cargo, "clippy"] + kernel + ["--", "-D", "warnings"], cwd=ROOT, env=env, check=True)
            return recipe.elf
        subprocess.run([cargo, "build"] + kernel, cwd=ROOT, env=env, check=True)
        # Validate the actual load segments against this BSP, on every build.
        from check_elf import check
        check(recipe.elf, device=recipe.device)
        image = publish(recipe)
        release_build.finish(recipe, image, provenance)
        return image
