# Compilateur GPU hors ligne OGEN

Cet outil PC compile les sept sources du compositeur en instructions Mali
T860 (Midgard) ou G71 (Bifrost). Il n'ouvre aucun périphérique et ne modifie pas
les images OGEN. Le noyau et ses pilotes restent en Rust, sans dépendance Mesa,
DRM, Linux ou Android à l'exécution.

Les sorties sont des **artefacts de recherche**, avec `runtime_loadable=false`
et `hardware_qualified=false`. La compilation seule ne valide pas les bindings,
descripteurs, conversions de couleur, blend, errata ou pixels sur le GPU réel.
Le manifeste expose les besoins mémoire, registres, UBO et valeurs système ; il
ne constitue pas encore l'ABI complète d'un pilote natif.

## Fabrication

Prérequis PC Linux : Python 3.12+, compilateurs C/C++17, Meson 1.3+, Ninja,
pkg-config, Bison, Flex, Mako/MarkupSafe, en-têtes libdrm et zlib. Des paquets de
distribution peuvent être extraits sous `.tools/panfrost/deps/usr` sans modifier
le système hôte ; le script reconnaît cette disposition x86_64 facultative.
Il n'installe pas lui-même de paquets système.

```sh
# Premier accès réseau explicite, archive vérifiée avant extraction/exécution.
python3 tools/gpu-shaders/build.py --fetch
# Puis entièrement hors ligne ; réutilise uniquement le compilateur vérifié.
python3 tools/gpu-shaders/build.py
```

`compiler.lock.json` fixe Mesa 24.3.4, son commit et le SHA-256 de l'archive.
`build.py` limite téléchargement/extraction, refuse une compilation concurrente
et des entrées modifiées pendant la construction. L'outil est conservé dans
`.tools/panfrost/bin` avec empreinte, options, sources de l'adaptateur et licence.
Les sources et objets temporaires sont supprimés après réussite ; l'archive
compressée est conservée pour reconstruire hors ligne. `--keep-build` les garde
pour investigation ; `--rebuild` ignore le cache du compilateur.

L'adaptateur utilise le frontend TGSI→NIR complet, les passes Panfrost de valeurs
système/framebuffer et les compilateurs par architecture. `frontend.py` abaisse
uniquement les alias historiques `SUB` et `ABS` en `ADD` avec négation et `MOV`
avec valeur absolue. Les shaders VirGL de l'OS ne sont pas modifiés. Les assertions
et diagnostics Mesa restent actifs. Une adaptation locale nomme distinctement
les symboles C11 `once_flag`/`call_once` de Mesa pour les glibc récents, sans
changer l'ABI pthread ou désactiver ses contrôles.

Le contrat d'entrées natives est explicite dans `vertex_abi.py`. TGSI ne
déclare pas leurs types : le frontend Mesa les crée en `vec4`, y compris avant
une opération `I2F`. Pour `Instance/1`, les attributs 1, 4, 5, 6 et 7 sont
réassignés à `ivec4` avant les passes natives ; les coins et couleurs restent
flottants/normalisés. Les types des déréférencements sont remis en cohérence et
NIR est validé. Cela évite une conversion entière→flottante lors du chargement
GPU, suivie d'une seconde conversion des bits par `I2F`.
Les masques d'entrées présentes et entières sont vérifiés dans le manifeste.
Un masque absent, une entrée inconnue ou un programme vertex non enregistré
est refusé. Cette correction conserve le format compact de 88 octets et les
sources communes VirGL ; elle ne rajoute aucune conversion CPU par sommet.

## Compilation et limites

```sh
# Exemples de cibles explicites, pas des identités mesurées sur la tablette.
python3 tools/gpu-shaders/compile.py --gpu-id 0x08602000 --output artifacts/mali-t860-new
python3 tools/gpu-shaders/compile.py --gpu-id 0x60001000 --output artifacts/mali-g71-new
# Programme de diagnostic constant, aucun argument de source arbitraire.
python3 tools/gpu-shaders/compile.py --gpu-id 0x60a00002 --profile diagnostic-flat --output artifacts/mali-g71-flat-new
python3 -m unittest discover -s tools/gpu-shaders/tests -v
```

Pour G71, le modèle utilise les bits `f00f` du mot produit, conformément au
[format Panfrost](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_device.h).
`60a00002`, relevé sur la tablette, sélectionne donc le compilateur G71 (`6000`).
Le manifeste conserve le GPU_ID brut demandé et sa révision, séparément du produit
de compilation. La validation Rust conserve tous ces bits : reconnaître la même
famille n'autorise pas l'échange de binaires entre variantes ou révisions. Les
artefacts restent hors ligne, non chargeables et non qualifiés sur le matériel.

La révision demandée est enregistrée, mais ne prouve pas sa qualification ni une
gestion de ses errata. Aucun nom commercial ne sélectionne implicitement de cible.
Chaque sortie est créée dans un nouveau dossier privé, jamais écrasée. Seules
les sources système enregistrées sont acceptées ; ce n'est pas un compilateur
exposé aux applications.

Chaque source est figée, normalisée et compilée deux fois, avec environnement
contrôlé et délai de 30 secondes par invocation. Tout diagnostic, incohérence de
métadonnées, changement du compilateur ou différence de code fait échouer le
lot. `manifest.json` n'est publié qu'après validation des sept paires. Les
empreintes lient source originale, source normalisée, frontend, compilateur et
code produit. Les programmes doivent respecter la limite commune de 64 Kio ; les
besoins de TLS/WLS sont explicites et le contrat sans débordement est indiqué.

Le bloc `native` versionné expose aussi les masques de registres préchargés,
textures, varyings, effets du fragment et formats de sortie choisis par le
compilateur. Leurs tailles, types et adresses relatives sont contrôlés avant
publication. Le frontend interdisant la promotion UBO vers des registres, un
compteur de constantes poussées non nul est refusé. Ces informations permettent
au BSP de construire les descripteurs sans deviner les besoins du binaire ; elles
ne rendent pas celui-ci qualifié sur le matériel. Le profil `diagnostic-flat`
compile seulement une source système fixe magenta, sans entrée, texture ni UBO,
pour isoler la première exécution de fragments des fonctionnalités du compositeur.

La reproductibilité vérifiée concerne deux exécutions du **même compilateur**,
pas des compilateurs reconstruits sur des hôtes différents. Les essais réalisés
ont produit sept programmes par famille sans TLS/WLS. Ils ne démontrent encore
ni l'équivalence des pixels sur Mali ni un gain de performances sur tablette.

Voir le [cœur graphique](../../docs/native-graphics.md) et la
[qualification matérielle T40](../../devices/mt6763-tablet/GPU.md).
