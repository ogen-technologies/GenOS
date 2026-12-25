# Exécution locale de l’assistant

## Propriétaires et limites

`native/inference` contient le contrat Rust `no_std`, les identités des modèles,
le parseur de capsule ELF et le cycle de vie des entrées/sorties privées.
`kernel/src/inference` possède une seule capsule CPU, sa continuation, sa mémoire
et ses appels restreints. Le backend doit être raccordé au `WorkLease` de
`gen-assistant` ; une compilation ou une réponse sur Ubuntu ne lui accorde pas
la disponibilité dans OGEN. Le courtier Rust conserve identité, époque, droits
et confirmations ; un JSON produit par le modèle ne les choisit jamais.

L’ABI applicative historique reste à 64 Kio et sa pile à 16 Kio, sans FP/SIMD.
La capsule IA est un ELF x86-64 statique distinct, plafonné à 32 Mio, avec pile
de 256 Kio gardée, allocation privée de 1 Gio et modèle public en lecture seule
inférieur à 1,5 Gio. Le profil QEMU IA réserve 8 Gio ; le profil courant de
512 Mio ne réserve aucune de ces régions. Il ne dispose pas d’un pilote audio.

Le chargeur conserve les octets et la version de `Handoff` UEFI1. Une extension
IA distincte lie trois réservations physiques au-dessus de 4 Gio au hash du
noyau signé. Le BSP vérifie bornes, types et couverture UEFI. Le noyau vérifie
le SHA-256 complet du modèle avant son mapping utilisateur RO/NX et efface le
padding de la dernière page. Les modèles restent hors des dossiers du coffre.

Les adresses physiques restent dans `devices/qemu-x86-64-uefi/boot_layout.rs`.
Le modèle utilise une fenêtre virtuelle à 64 Gio et le travail privé une fenêtre
à 128 Gio, séparées des alias physiques et des GOP/BAR PCI sous 4 Gio. Les mappings
matériels refusent les recouvrements avec toutes les fenêtres IA et leurs gardes.
L’image et la pile ont leurs propres fenêtres. Des barrières PDE/PDPT retirent
les droits EL0 à chaque retour de quantum : conserver les PTE pour la reprise
ne permet pas à une application legacy de les lire.

Le profil IA possède 4096 tables, soit 16 Mio BSS, contre 512 tables/2 Mio pour
le PC ordinaire inchangé. Cela ajoute 10 Mio à la première version IA de 1536
tables. Cette dernière ne couvrait pas le contrat : modèle de 1,5 Gio et travail
de 1 Gio avec leurs deux alias nécessitent déjà 2560 PT, avant image, pile,
hiérarchie et mappings matériels. Le plan pur compte ces coûts sans supposer de
partage, avec une borne du noyau de 63 Mio. Il préalloue les hiérarchies avant
CPL3 ; fautes, copies et quanta ne créent aucune table. Le mapper refuse les
traductions ou permissions absentes du plan BSP. Le heap reste plafonné à 1 Gio.

## Moteurs et actifs figés

Le fichier [`models.lock.json`](../native/inference/models.lock.json) fige
taille, SHA-256, licence, URL et révision. Il ne confère aucune autorité de
publication ou d’installation physique. Les archives de code viennent de leurs
commits exacts ; elles sont vérifiées avant extraction bornée. Le checkout
AI-Center `07269061b214848fd674387d423ebb8602cf2781` reste une référence en lecture
seule et n’est pas le moteur compilé de ce port.

| Élément | Référence sélectionnée |
| --- | --- |
| Inférence texte | llama.cpp1.0.0, `b1b770d90d94cad9e9ea5b993bdbc383a522fb28` |
| Profil de capacité | LMStudio Qwen3.5-2B Q4_K_M, 1 270 808 032 octets |
| Profil rapide | LMStudio Qwen3.5-0.8B Q4_K_M, 527 502 816 octets |
| Candidat primaire évalué | Qwen officiel Qwen2.5-Coder-1.5B-Instruct Q4_K_M, 1 117 320 768 octets |
| Reconnaissance | whisper.cpp1.9.5, modèle **base multilingue**, 147 951 465 octets |
| Synthèse prévue | Kokoro-82M1.0 ONNX int8, voix française `ff_siwis` séparée |
| Phonémiseur | eSpeak-NG : source/données et ABI native à qualifier séparément |
| Mot d’activation | Désactivé ; MicroWakeWord/TFLiteMicro et modèle spécifiques non qualifiés |

Whisper possède un vrai worker CPU statique et un outil de transcription de la
fixture publique JFK. `OGAQ/1` accepte uniquement du PCM16LE mono 16 kHz, au plus
30 secondes ; `OGAS/1` rend du texte UTF8 borné à 16 Kio. Ce worker n’est pas encore
raccordé au contrôleur natif de modèle ou à un pilote audio. Les modèles vérifiés
ne signifient ni capture audio native ni synthèse OGEN disponible. Aucun
microphone n’est ouvert par ces commandes. Le phonémiseur ne peut pas être
remplacé par des octets de texte, ni le moteur ONNX par un son de démonstration.

Sources : [llama.cpp1.0.0](https://github.com/ggml-org/llama.cpp/releases/tag/v1.0.0),
[Qwen2B](https://huggingface.co/lmstudio-community/Qwen3.5-2B-GGUF),
[Qwen0.8B](https://huggingface.co/lmstudio-community/Qwen3.5-0.8B-GGUF),
[Whisper](https://github.com/ggml-org/whisper.cpp/releases/tag/v1.9.5),
[Kokoro ONNX](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX),
[voix française](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md).

## Frontière C++ contrôlée

Le moteur utilise la bibliothèque C++ statique du compilateur figé dans la
provenance du producteur. Il s’exécute en CPL3, pas dans le noyau. Le contrôle
reste Rust. Le noyau n’ajoute pas un système de fichiers ou une ABI POSIX aux
applications : seuls les appels nécessaires à cette capsule sont dispatchés.

Le descripteur3 ne désigne que le modèle épinglé et RO. `openat` refuse toute
autre cible ; allocation et TLS restent dans les régions privées. Création de
processus/threads, exécution, sockets, mappages exécutables et chargement de
bibliothèques sont refusés. Le CPU backend est lié statiquement ; les wrappers
de liaison écartent la découverte de plugins. Aucune clé du coffre, autorité
cloud ou API d’action OS n’est transmise au moteur.

Le format de résultat `OGIF/1` borne la sortie à 16 Kio. Une requête `OGIQ/1`
sépare le prompt de 16 Kio du schéma de 32 Kio généré par Rust selon rôle,
catalogue et phase. La conversion générique upstream JSON-schema vers GBNF
conserve le choix de l’action et de ses arguments. Sa capacité de 256 Kio couvre
le catalogue Studio complet (environ 181 Kio de GBNF), sans retirer de commandes.
Le parseur de production de `gen-assistant` reste autoritaire pour les types,
tailles, scopes, droits et revues. La phase « Modifier » n’autorise pas `done`
avant un véritable receipt de commit. Une phrase du modèle n’est pas un receipt.
Contexte et sortie sont explicites (768/1024 et 64/128 tokens). Limites atteintes,
fautes et réponses invalides ne produisent aucune action.

Chaque quantum arme une échéance APIC indépendante d’au plus 5 ms. La
continuation possède ses registres, FS et état FP. Le profil SSE2 utilise
FXSAVE ; le profil AVX2 séparé utilise une zone XSAVE privée bornée à 1 Kio,
avec XCR0 exactement7 (x87/SSE/AVX). AVX512 et AMX sont exclus. Retour au noyau,
annulation et changement d’époque retirent l’accès avant toute publication.
L’effacement et la quiescence doivent être terminés avant de déclarer une
annulation complète. Ces contrats nécessitent les sondes natives ; une fonction
d’annulation coopérative du moteur ne constitue pas cette preuve.

Une entrée `SYSCALL` dont le quantum est déjà expiré reprend à l’instruction
elle-même, sans E/S préalable. Une opération achevée sauvegarde au contraire son
résultat et reprend après cette instruction. La sonde force une lecture dans
ces deux états et vérifie qu’elle n’est ni perdue ni consommée deux fois.
Elle couvre aussi les deux encodages canoniques du descripteur anonyme `-1`
(entier C de 32 bits ou entier signé étendu), sans admettre de fichier modifiable.

## Outils utilisables

```sh
source scripts/env.sh
python3 tools/inference-lab/lab.py acquire llama-source
python3 tools/inference-lab/lab.py acquire qwen35-08b-q4km
python3 tools/inference-lab/lab.py build-llama --profile avx2
cargo build --offline --locked -p gen-assistant --example validate_tool
python3 tools/inference-lab/measure.py --profile avx2
python3 tools/inference-lab/measure.py --model qwen25-coder-15b-q4km --profile avx2 --fixture studio --typed-schema
python3 tools/inference-lab/lab.py build-whisper --profile avx2
python3 tools/inference-lab/voice_measure.py
```

Le vérificateur/mesureur ne prend que la fixture publique de routage. Il
vérifie les actifs, isole le processus hôte, impose un délai et ne journalise
aucune saisie utilisateur. Son résultat conserve toujours
`native_ogen_admitted:false`.

Les diagnostics du noyau utilisent le cache Cargo existant. `snapshot.py`
capture les sources publiques et leurs assets compilés, sans `state/`, modèles,
coffres, `target/` ou installation hôte. Il résout uniquement la copie du lock
offline, archive les octets exacts et produit un reçu distinct non promouvable :

```sh
python3 tools/inference-lab/snapshot.py --variant inference-preview
# Une fois cette composition exacte préparée côté producteur :
python3 tools/inference-lab/qemu.py --prepared "$PREPARED" --variant inference-preview
```

Une preuve finale du workspace courant reste distincte de ces diagnostics.
Les anciennes preuves PC ne sont jamais réattribuées. Aucun outil ne touche un
coffre personnel, une partition, Secure Boot ou un appareil physique.

## Mesures et admission

Les rapports sous `artifacts/inference-*` séparent temps CPU hôte, temps mural,
taille/ISA/contexte, nombre de tokens et validateur métier. Les poids viennent
d’être vérifiés : le cache de fichiers est chaud, mais le contexte privé est
neuf. Les premières mesures ne sont pas une qualification sur PC physique.

La référence initiale2B sans AVX prend environ35,9 s CPU pour29 tokens JSON.
Le0.8B SSE2 prend environ28,9 s CPU. Ces profils ne tiennent pas le budget de
6 s CPU en60 s à100 ms/s ; leurs admissions restent refusées. Le profil hôte
0.8B AVX2 avec grammaire JSON produit31 tokens valides en environ3,7 s CPU.
Cette mesure motive sa qualification native ; elle ne relève aucune limite et
ne suffit pas à annoncer la disponibilité dans OGEN. Le premier diagnostic
natif a vérifié les réservations hautes et le modèle2B, puis contenu une
instruction BMI2 non admise ; les options implicites CMake ont été corrigées.

Les vrais prompts de production ont aussi été mesurés. Avant la politique de
phases, 0.8B, 2B et Coder proposaient parfois une action incorrecte ou une fausse
fin de mutation ; ces échecs sont conservés. Avec phase « Modifier », grammaire
typée et exemples génériques, le Coder officiel passe le véritable validateur
pour la délégation Router et le patch Studio. Il consomme toutefois 16,071 s et
24,619 s CPU à froid : préfill de 10,439/16,473 s, décodage de 4,975/7,478 s.
Cela dépasse les 6 s CPU permises en 60 s à 100 ms/s. Aucune disponibilité n’en
est déduite et aucun quota n’est relevé.

Le worker traite une seule inférence, libère contexte/modèle puis termine.
Les poids physiques publics restent hors du coffre, mais les métadonnées du
moteur sont reconstruites ; aucun cache KV de préfixe public n’est implémenté.
Une persistance devra séparer et mesurer préparation publique et contexte privé
par Scope, effacer ce dernier avant quiescence et auditer les caches mutables
du modèle/tokenizer. Une interface abstraite n’est pas annoncée « prête ».

Le diagnostic natif x86-64 a ensuite achevé le vrai modèle **Qwen0.8B AVX2**
dans une capsule CPL3, depuis le noyau `deab5bcfc8050ed0…` et l’archive de sources
`3cd48ffecd0523b4…`. Sa fixture publique réduite de routage a produit un JSON
`os.navigate(settings)` accepté par le parseur Rust de production. Les sondes
vérifient la reprise des appels système sans perte ni double lecture, les deux
encodages du descripteur C, l’état x87/AVX2 préservé pendant les préemptions, le
refus des lectures legacy et du `SYSCALL` non possédé, puis l’annulation,
l’effacement et la quiescence. Le disque jetable est resté inchangé.

Cette preuve **porte sur l’isolation**, pas sur l’admission de l’assistant. Sous
QEMU TCG, elle compte 24 930 quanta, 126,348 s d’exécution comptabilisée dans
l’invité et 138,859 s murales hôte. Le plus long quantum observé est de 19,691 ms,
au-delà de l’échéance armée à 5 ms. Ces temps ne sont ni des mesures CPU natives
du PC, ni une validation du quota de production. L’admission reste fermée, pour
ce dépassement et pour les coûts des vrais prompts de production ci-dessus.
Le rapport distinct `artifacts/inference-native-summary.json` conserve les SHA
complets et les références exactes ; aucune ancienne preuve PC n’est réattribuée.

La fixture Whisper publique de 11 s est transcrite en 5,158 s CPU, 5,160 s murales,
RSS maximal 243088 Kio. Cette mesure hôte ne qualifie ni un pilote de capture,
ni la synthèse Kokoro native, ni l’exécution ASR en CPL3.

La disponibilité exige encore la preuve du même modèle/ISA sous lease natif,
préemption et état FP privés, fautes/mappages refusés, annulation/effacement,
retour indépendant et résultat accepté par le véritable parseur métier. La
capture et lecture vocales exigent en plus un pilote audio admis et un
propriétaire de buffers/permissions réellement raccordé.
