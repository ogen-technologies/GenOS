---
name: crelander-t40
description: Diagnose, configure, recover, and maintain the CRELANDER T40_EU / k63v2_64_bsp MediaTek MT6763 tablet running the current LineageOS 19.1 Android 12L GSI with its stock Android 9 vendor. Use for camera HAL3/provider failures, rear S5K3L2 or front GC5025 photo/video/flash problems, jack and speaker routing, headset gain, boot logo or bootanimation work, post-reboot recovery, ADB application installation, hardware identity and storage verification, or any safety-sensitive T40 system task.
---

# CRELANDER T40

Traiter cette tablette comme une plateforme précise, pas comme un appareil
Android générique. Préserver sa bootabilité et préférer les corrections
réversibles sous `/data/local/tmp`.

## Commencer par identifier l'appareil

Exécuter depuis n'importe quel répertoire :

```sh
SKILL_DIR=/path/to/skills/crelander-t40
"$SKILL_DIR/scripts/t40-agent-helper.sh" status
```

Ne jamais se fier à `ro.product.model`, qui vaut actuellement
`Phh-Treble vanilla`. Exiger `ro.product.board=k63v2_64_bsp` et
`ro.hardware=mt6763` avant toute mutation. Vérifier aussi le numéro de série
ADB lorsque plusieurs appareils peuvent être connectés.

## Charger le contexte utile

Lire complètement `references/safety-and-identity.md` avant toute mutation.
Lire ensuite uniquement la référence du domaine concerné :

- caméras : `references/camera.md` ;
- jack, haut-parleurs ou gain casque : `references/audio.md` ;
- premier logo MediaTek ou animation Android : `references/boot-logo.md` ;
- applications, GSI, stockage ou maintenance générale :
  `references/system-and-apps.md` ;
- persistance caméra/audio, vérification post-reboot ou restauration de
  `system` : `references/persistence.md` ;
- inventaire des binaires, sources et éléments volontairement exclus :
  `references/artifacts.md`.

Ne pas redécouvrir les hypothèses déjà éliminées dans ces références.

Charger les historiques uniquement pour reconstituer une régression complexe :
`references/camera-history.md`, `references/audio-history.md` ou
`references/persistence-history.md`.

## Ressources du paquet autonome

Dans l'export bibliothèque, les exécutables validés, leurs sources et la
bootanimation de référence résident sous `assets/t40-bundle/`. Le helper résout
ce chemin automatiquement. Ne jamais exécuter un binaire qui ne passe pas son
`SHA256SUMS` ou son `MANIFEST.sha256`.

## Utiliser le helper déterministe

```sh
"$SKILL_DIR/scripts/t40-agent-helper.sh" ACTION
```

Actions principales :

- `status` : inventaire global en lecture seule après validation de l'identité ;
- `bundle-verify` : vérifier localement tous les manifests, sans tablette ;
- `post-boot` : réactiver seulement les helpers caméra/audio absents ;
- `verify` : vérifier caméras, audio, propriétés temporaires et SELinux ;
- `persistence-verify` : vérifier le hook PHH exact, ses permissions, le
  bundle root-only et les fonctions relancées automatiquement ;
- `persistence-data-install` : remettre uniquement le bundle d'autostart sous
  `/data`, sans écrire de partition ;
- `camera-install|camera-start|camera-verify|camera-diagnose|camera-restore` ;
- `audio-install|audio-start|audio-status|audio-stop` ;
- `logo-status` : distinguer et inventorier logo brut et bootanimation ;
- `apps-status` : inventorier les paquets pertinents ;
- `restore-runtime` : arrêter le gain casque et restaurer le service caméra
  stock, sans effacer les bundles de données.

Toujours lancer `status` avant une action mutante. Depuis l'installation du
hook permanent le 11 août 2026, attendre la fin de `phh_on_boot`, puis utiliser
`persistence-verify`. `post-boot` est désormais un fallback de récupération,
pas la procédure normale.

## Discipline de résolution

1. Capturer l'état initial et confirmer le bon appareil.
2. Identifier la première erreur déterministe, pas les cascades secondaires.
3. Comparer système Android 12, VNDK28, vendor et stock Android 9 lorsque
   l'ABI est impliquée.
4. Faire une seule modification réversible, puis un seul test mesurable.
5. Restaurer les propriétés et services temporaires, même après un crash.
6. Valider la fonction réelle : capture et lecture vidéo, routage audio
   perceptible, ou démarrage complet selon le domaine.
7. Conserver une preuve concise dans le journal technique du contexte.

## Persistance actuellement installée

La copie exacte de `/system/bin/phh-on-boot.sh` contient un petit bloc balisé
qui appelle le lanceur root-only sous `/data/local/tmp/t40-persistence` via
`runcon u:r:su:s0`. Ce chemin a été validé deux redémarrages de suite : deux
caméras, helper audio actif, HAL vide et SELinux `Enforcing` sans ADB root.

Ne jamais repatcher à l'aveugle ni flasher `boot`/`vendor`. Lire
`references/persistence.md` avant toute intervention : le hook est lié à cette
image Lineage précise et une mise à jour de `system` peut l'effacer.
