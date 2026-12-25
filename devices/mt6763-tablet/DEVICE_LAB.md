# Device Lab — MT6763 / CRELANDER T40

Ce document regroupe les procédures de laboratoire propres à cette carte.
Les commandes sont exécutées depuis la racine du dépôt. Les règles communes
restent dans le [guide du compagnon](../../tools/device-lab/README.md).

## Dossier de campagne et reprise GPU

L’adaptateur hors ligne `campaign.py` relie les plans `owned-probe`, leur journal
d’installation, les rapports USB bruts et l’image OGEN réservée pour le retour.
Il recalcule les catégories GPU et d'affichage, de l'identité au changement de
tampon ; les
succès des images précédentes ne qualifient pas le prochain noyau. Le protocole
commun est décrit dans [Campagnes Device Lab](../../docs/device-campaigns.md).

Les résultats historiques et leurs limites sont détaillés dans [GPU.md](GPU.md).
Un essai plus récent non résolu ne doit pas être masqué par un ancien succès.
Présentation synchronisée, pilote persistant, révocation des surfaces privées
et recharge native restent distincts. L’accélération permanente n’est pas
déclarée prête. Le dossier privé courant est référencé dans
`state/devices/mt6763-tablet/continuation.json`.

La préparation de campagne archive le diagnostic et l’image de retour, sans
changer BOOT. Pour un essai, conserver le parcours qualifié `owned-probe` avec
rapport USB : ne pas réintroduire les manipulations de débranchement utilisées
par les anciens diagnostics visuels décrits plus bas. Le retour de maintenance
et l’accès USB nécessaire à la session sont vérifiés avant lancement.

## Essai autonome avec câble conservé

Le mode USB est une variante explicite du diagnostic ; il n'entre pas dans
l'image permanente. Il mesure d'abord le GPU, puis expose le rapport public
figé pendant le reste des 45 secondes, avant de revenir automatiquement en
Fastboot. Les diagnostics IRQ/mémoire/DMA démarrent après l'initialisation du
timer et du contrôleur d'interruptions, avant de figer le rapport. Le polling
USB ne conserve aucune section critique. Ce mode s'exécute avant l'UI applicative,
les entrées et l'ouverture du coffre. Le tampon d'affichage existant est initialisé
pour montrer une progression publique si le transport ne répond pas ; aucun
second tampon n'est ajouté. La session `fe0a6af9` a confirmé la collecte du
rapport GPU/pixels sans observation de l'écran ; les interruptions JOB/MMU et
la présentation restent des qualifications distinctes. Le retour Fastboot de
cet essai a pris environ 65 s et reste à stabiliser. Chaque restauration est
suivie d'une lecture de l'image OGEN dans le recovery préservé.

Pour isoler le transport, employer `--kind gpu-dependencies` : il ne met pas
le GPU sous tension et ne soumet aucun travail. L'écran indique la session,
l'étape, le dernier registre observé et son erreur (zéro signifie aucune erreur
signalée, pas un test terminé). Les étapes `01..04` couvrent l'entrée, le relevé
des dépendances, les interruptions optionnelles et le gel du rapport ; `10..16`
couvrent l'identité USB, la déconnexion, le DMA hérité, les files, le PHY,
EP0 et la connexion. Une erreur reste affichée dans le budget initial de 45 s,
sans réessai. Les compteurs sont présentés au plus une fois par seconde, en
dehors du traitement des paquets. Un watchdog ou une faute précoce peut
interrompre cet affichage ; un retour Fastboot seul ne prouve pas l'exécution.

```sh
source scripts/env.sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-clear --step prepare --usb-results --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL" --calibration-profile "$TOUCH_PROFILE" \
  --output "$NEW_PROBE_DIRECTORY"
python3 tools/device-lab/main.py qualify-local --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" \
  --plan "$NEW_PROBE_DIRECTORY/plan.json"
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-clear --step run --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL" --plan "$NEW_PROBE_DIRECTORY/plan.json"
```

`qualification.py` raccorde les diagnostics GPU possédés au contrat commun de
sécurité. Cinq faits locaux sont actuellement vérifiés : lisibilité exacte
des sauvegardes, confinement du diagnostic, compatibilité du retour OGEN et
frontières de stockage et reprise du journal après interruption de l'hôte.
Cette dernière preuve rejoue dix scénarios avec stockage et USB simulés :
réponse perdue, déconnexion, retour absent, échec de restauration et reprise
du réglage de démarrage. Aucun processus externe n'est permis pendant ces
scénarios ; ils ne qualifient ni une coupure électrique ni une relecture flash.
Le reçu lie unité, firmware, code de vérification,
image et retour ; il ne contient ni numéro de série en clair ni permission de
flash. Son évaluation relit les contrôles hors ligne et le journal courant.
Un acquittement de restauration ne devient jamais une preuve de relecture.
La recharge, le secours physique, la réserve récente et les autres qualifications
matérielles restent à établir. La présence de ce vérificateur ne débloque donc
pas à elle seule `run`, les calibrations ou l'installation permanente.

Le lancement `campaign run --step native` relit automatiquement l'identité,
en lecture seule, avant les admissions. Ce précontrôle utilise la même action
que la collecte manuelle ci-dessous ; il ne redémarre pas l'appareil et ne
renouvelle pas les mesures électriques ou les preuves de restauration.
Pour les parcours hors campagne, cette action reste disponible séparément :

```sh
python3 tools/device-lab/main.py maintenance --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --action identify
```

Le reçu conserve la version LK, le déverrouillage, les tailles BOOT/recovery et
la limite de transfert réellement lues, avec le port USB stable et l'empreinte
de l'unité. Il accorde uniquement `identity.bound`, sans attestation matérielle
ni qualification électrique. Une nouvelle lecture interrompue invalide la
précédente. Le changement de firmware ou de code de qualification exige une
nouvelle collecte ; celle-ci ne redémarre et ne flashe jamais la tablette.

Quand le recovery conservé ne donne pas de shell autorisé, le parcours
[`reference-probe`](REFERENCE.md) prépare un collecteur Rust en lecture seule :
mesures brutes d'alimentation et empreinte de l'image OGEN déjà écrite. Il
conserve le recovery original et n'accorde aucune admission GPU à partir d'un
simple succès de transfert. Ses résultats matériels doivent être observés et
interprétés séparément des vérifications simulées.

Pour limiter la durée d'un essai autonome, ajouter **`--short-usb` à `prepare
--usb-results`**. L'image porte un marqueur natif distinct, sa durée de retour
passe de 45 à **20 secondes**, et le plan vérifie cette concordance. Les délais
de sécurité, d'arrêt GPU et de restauration ne sont pas raccourcis. Cette option
ne s'applique ni à l'OS permanent ni aux diagnostics visuels sans USB. Une
absence de rapport dans cette fenêtre reste un échec de collecte, jamais un
résultat positif. La durée réduite n'est pas une mesure de gain énergétique.

La commande `run` réserve une seule unité, vérifie les contrôles de l'image,
conserve le port USB physique et journalise le réglage LK `off-mode-charge`.
Elle le positionne temporairement à `0`, en vérifiant sa relecture. L'émulation
du LK exact confirme que, câble présent sans autre demande de démarrage, cette
valeur sélectionne le mode normal `0` au lieu du mode charge `8`. Cette preuve
hors ligne ne remplace pas l'essai physique.

La tentative écrit uniquement l'image BOOT et ce réglage temporaire de
l'environnement LK. Elle ne modifie ni l'exécutable du chargeur, ni recovery,
GPT ou userdata. Au retour, elle restaure l'OGEN exact déjà observé, rétablit
le réglage initial, puis reste en Fastboot. La réception du rapport est liée
à l'image et à l'identifiant de tentative ; l'absence de rapport ne valide
aucun résultat GPU. Le délai PC est borné à 180 secondes, avec opérations USB
bornées et sans répétition automatique d'une écriture ou d'un redémarrage.
Le lanceur sauvegarde aussi le rapport complet reçu avant de l'interpréter.
Une fois BOOT et le réglage LK restaurés, `owned-probe --step replay` peut
reprendre son décodage depuis le journal, sans connexion USB ni nouvel essai.
Cette commande vérifie l'empreinte de la capture, l'image, la session, la
tentative et le port d'origine. Elle conserve l'échec de réception initial
dans l'historique et ne remplace jamais un rapport différent.
Le journal conserve aussi les changements de présence et d'identifiants USB du
seul port sélectionné (32 événements maximum, début et dernier état conservés).
Il distingue cet historique hôte du reçu natif lié à la session ; un passage
par Preloader ou Fastboot n'accorde aucune capacité GPU. Un passage trop bref
entre deux observations peut manquer. Ce relevé ne collecte aucun contenu
applicatif et reste dans les preuves privées de l'unité.
La collecte inclut aussi les erreurs d'énumération du noyau hôte (port exact,
fenêtre de l'essai, bornes du [collecteur commun](../lab-protocol/README.md)).
L'essai `1088b8b8` du 9 novembre a ainsi montré une connexion à pleine vitesse
puis des erreurs de lecture de descripteur `-71`, sans rapport natif reçu. Cela
localise la prochaine vérification sur le transport EP0/PHY ; ni le protocole
USB ni le rendu GPU ne sont encore qualifiés par cet essai.
La session suivante `2bb94803` a atteint l'étape USB `16`, erreur nulle,
2 resets, 13 requêtes et 9 paquets photographiés. Le PC a lu les descripteurs
OGEN et la session complète, sans erreur d'énumération, mais n'a pas pu ouvrir
le nœud USB pour recevoir le rapport. La résolution de cet accès relève du
[helper hôte temporaire](../lab-protocol/README.md#droits-usb-sur-le-pc-linux),
pas d'une modification des registres du GPU ou de la sécurité de l'OS.

Après interruption, `--step restore --stay-fastboot` reprend aussi le réglage
USB depuis le journal. Si aucun transport de cette unité n'est présent, aucune
autre unité ou commande de réinitialisation du PC ne sert de remplacement.

### Admission et batterie avant un essai

Les [admissions communes](../../docs/device-safety.md) bloquent désormais les
nouveaux essais physiques de cette carte : le contrat complet de recharge et
de secours reste non qualifié. Ce refus s'applique aux scripts directs et au
runner autonome avant tout réglage USB. Préparation, analyse, rapports et reprise
d'une restauration existante restent disponibles. Les preuves historiques ne
sont pas effacées et ne sont pas promues en qualification complète.

Le collecteur de référence permet désormais de joindre la recharge observée
et la relecture du retour OGEN à cette évaluation, selon les critères de
[REFERENCE.md](REFERENCE.md#interprétation-pour-un-diagnostic-gpu-court).
Ces deux faits ne suffisent pas à autoriser une installation permanente.

Le runner autonome réalise ses deux admissions sur un journal sans opération
en attente. Le démarrage acquiert ensuite lui-même le réglage USB temporaire,
relit la réserve annoncée puis journalise l'écriture BOOT. Une opération
antérieure en attente reste refusée ; le réglage du nouvel essai ne peut plus
faire échouer son propre contrôle d'admission. Une erreur après acquisition
rétablit ce réglage, et ne réécrit BOOT que si une intention BOOT existe.

`start` et `run` lisent `battery-voltage` et `battery-soc-ok` après vérification
du chargeur exact, avant tout changement de réglage ou envoi d'image.
[`probe_power.py`](probe_power.py) exige une réserve annoncée d'au moins
**3 700 mV** et `yes`. Cette marge est une politique de laboratoire propre à
cette carte, pas un pourcentage de charge ni une limite à transférer aux futurs
appareils. Une observation absente ou invalide bloque l'essai. Le relevé et la
session prévue sont conservés sans remplacer le dernier résultat matériel.

Ces variables peuvent être figées par LK : elles ne prouvent pas une mesure
fraîche ni une recharge effective. Le 9 novembre, `3520mV` et `yes` ont coexisté
avec le refus natif `low power, need battery charging.`. `usb_check.py` rejoue
le comparateur exact de LK autour de **3 500 mV**, acquisition de tension
simulée ; le contrôle natif réel reste souverain. Il n'est jamais contourné.
Le pourcentage OGEN est également estimé : un plafonnement rapporté à 20 % ne
prouve pas une batterie défaillante. La gestion native de recharge demeure
à porter ; voir les [limites et preuves d'alimentation](POWER.md).

L'admission du **démarrage** est distincte du téléchargement : le comparateur
LK rejoué par [`boot_power_check.py`](boot_power_check.py) demande l'arrêt en
Fastboot/Recovery sous 3 450 mV, avec ou sans câble. Ses 32 cas synthétiques
ne constituent pas une mesure de la tablette. Lorsqu'une sélection mène à
l'écran noir sans câble, puis au logo batterie faible et à OGEN avec câble,
conserver ces observations dans le dossier de l'unité et arrêter les essais
de redémarrage identiques. L'absence de Fastboot interdit l'envoi d'une nouvelle
image ; elle n'autorise ni l'abaissement des seuils, ni un writer firmware
alternatif, ni la clôture du journal de restauration en attente.

Un refus explicite d'alimentation interrompt l'essai sans renvoyer immédiatement
une image de restauration. Seul le réglage temporaire `off-mode-charge` est
rétabli. L'intention BOOT reste **en attente**, sans affirmer ce qui est stocké,
jusqu'à la reprise explicite après recharge avec `--step restore --stay-fastboot`.
La restauration n'impose pas la marge de départ de 3 700 mV ; elle reste soumise
au contrôle du bootloader. Si une restauration échoue, le réglage USB est traité
indépendamment, et les deux états restent distincts dans le journal.

Chaque erreur conserve l'opération et sa tentative. Le lancement d'une nouvelle
tentative efface les réponses BOOT et observations USB courantes devenues
périmées ; les preuves archivées ne sont pas supprimées. Une ancienne réponse
`Writing 'boot' OKAY` ne peut donc pas masquer le refus du nouvel essai.
Une préparation hors ligne peut avancer pendant cette attente si elle garde
le même rollback OGEN réservé. Elle ne modifie pas le journal de restauration
et n'autorise pas un lancement tant que celle-ci reste en attente.

Le 9 novembre, `reboot-bootloader` a été acquitté mais l'utilisateur a observé
OGEN, sans retour Fastboot sur le port sélectionné. Cette commande n'est donc
pas un mécanisme fiable d'actualisation automatique de la batterie sur cette
unité. L'outil doit constater le transport réellement revenu et ne jamais
enchaîner des redémarrages sur la seule foi d'un acquittement.

L'adaptateur Rust `port/src/usb_diag.rs` réserve EP0 en PIO, sans DMA ni IRQ USB.
Il refuse un état hôte ou des canaux DMA inconnus, arrête les deux files QMU
héritées de LK puis les désactive. Le relevé photographié de la session
`7824d87d` a montré `USBGCSR=0x8000` : ce champ extérieur aux deux activations
EP1 reste conservé, sans lui attribuer une signification matérielle inconnue.
L'adaptateur retire seulement les bits `0` et `16`, avec relecture ; les autres
files et champs non qualifiés restent refusés. Aucun registre global n'est
écrit lorsque les deux activations sont déjà absentes. `usb_check.py` rejoue
les deux opérations de désactivation du noyau original exact pour vérifier
leurs masques et la conservation des autres bits sur huit cas synthétiques.
Ces opérations correspondent aux masques du
[contrat QMU MediaTek](https://android.googlesource.com/kernel/mediatek/+/refs/heads/android-mediatek-mooneye-3.18-nougat-mr1-wear/drivers/misc/mediatek/usb11/mtk11_qmu.h) ;
l'applicabilité à cette carte est recoupée avec son firmware exact.
Sa séquence PHY est confrontée aux routines
exactes du LK sauvegardé (`usb_check.py`, empreinte vérifiée). Le BSP ne mappe
que deux pages supplémentaires de registres et réserve au plus deux pages de
tables supplémentaires, soit 8 Kio. Le rapport réutilise le format public du
journal existant ; aucune allocation ou I/O n'est ajoutée aux frames de l'OS.

Le protocole partagé et le lecteur PC sont décrits dans
[`lab-protocol`](../lab-protocol/README.md). Les sémantiques EP0 sont comparées
aux [registres MUSB](https://github.com/torvalds/linux/blob/v6.12/drivers/usb/musb/musb_regs.h)
et aux [phases de contrôle](https://github.com/torvalds/linux/blob/v6.12/drivers/usb/musb/musb_gadget_ep0.c).
Le code Linux/LK reste une référence hôte ; seuls les adaptateurs Rust OGEN
s'exécutent dans l'image native.
La réponse IN libère d'abord le paquet SETUP (`CSR0=0x40`) puis attend que
`RXPKTRDY` soit effectivement effacé avant de remplir le FIFO partagé. Cette
séquence est aussi rejouée depuis le noyau exact (`0x50812c..0x508224`) sur
trois complétions synthétiques. Le Rust attend au plus 32 passages de polling,
un seul relevé par passage, sans boucle bloquante ni affichage pendant le
traitement du paquet. Un reset ou un nouveau SETUP annule la réponse en attente.

| Besoin | Document de référence |
| --- | --- |
| Identité matérielle, état et organisation | [README du périphérique](README.md) |
| Pilotes, adresses, mémoire et recherche du port | [Portage](PORTING.md) |
| Installation permanente et reprise | [Installation](INSTALLATION.md) |
| Arrêt provisoire et limites de l'alimentation native | [Alimentation](POWER.md) |
| Résultats matériels publiables | [Preuves](evidence/) |
| Captures, originaux et journaux privés | `state/devices/mt6763-tablet/` et dossiers d'essai liés |

Le démarrage normal et le retour automatique Fastboot sont désormais
[validés](evidence/2026-11-08-native-normal-boot.json). Les procédures ci-dessous
restent celles des diagnostics bornés ; après transfert du volume à OGEN,
utiliser le parcours d'installation et son journal, pas une restauration de diagnostic.

## Atelier interactif et calibration

```sh
python3 tools/device-lab/main.py serve --device mt6763-tablet
# Entrée équivalente : python3 scripts/device.py lab-ui --device mt6763-tablet
```

Ouvrir **http://127.0.0.1:8766**. Sans profil, omettre `--device` pour commencer par l'inventaire. Avec plusieurs appareils, ajouter `--serial "$DEVICE_SERIAL"`. Aucun accès USB ne se déclenche au chargement de la page. Les actions d'inventaire et de calibration sont explicites, leur progression et leur journal restent visibles. Un seul travail s'exécute à la fois. Les contrôles natifs conservent en plus leur verrou USB et leur restauration durable.

L'atelier est limité à la boucle locale, avec contrôle d'origine, jeton de session et actions typées ; il n'expose ni shell ni choix de partition. Les journaux sont privés. La fermeture du navigateur ou du serveur ne coupe pas le sous-processus chargé d'une restauration.

Le registre décrit douze parcours : tactile, écran, boutons, mouvement/orientation, haut-parleurs, microphones, caméras, batterie/charge, thermique, connectivité, stockage et horloge. **Le parcours natif tactile est implémenté pour la T40.** Les autres attendent leur adaptateur/pilote et restent affichés comme indisponibles. Les contrats de prérequis utilisent le même catalogue que l'inventaire. Aucune donnée Android ou simple présence USB ne valide une calibration native.

La mire apparaît directement sur la tablette, au-dessus de l'UI : cinq cibles successives, un doigt à la fois, maintien bref puis relâchement. La progression se fait sur l'appareil pendant la déconnexion USB ; l'hôte n'invente pas un suivi en temps réel quand aucun transport n'est disponible. Trois points calculent les axes et l'échelle ; deux contrôles indépendants vérifient la précision. Les appuis instables, les contacts multiples et les erreurs de transport ne peuvent pas activer les applications sous la mire. Une fois le parcours réussi, l'UI OGEN reçoit les événements neutres de sa HAL.

L'agent mathématique partagé est dans [`devices/lab-agent/`](../../devices/lab-agent/). Le rendu et l'adaptateur MMIO T40 restent dans son environnement de développement. Les profils n'incorporent aucune permission, adresse matérielle ou instruction de flash.

```sh
python3 tools/device-lab/main.py calibrate --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind touch
```

Cette commande prépare une image neuve, exécute les dix contrôles hors matériel, conduit l'essai et sa restauration, puis produit `state/device-lab/<date>/touch-profile.json` uniquement si les cinq cibles et la vérification indépendante passent. Le sélecteur d'unité est haché ; le profil contient les seules mesures explicites de calibration, sans trajectoires ou texte saisi. Le profil s'exporte depuis l'atelier. La précision mesurée et les événements HAL réellement consommés restent deux résultats distincts.

Pour réutiliser un profil dans une image de développement, sans recommencer les cinq points :

```sh
python3 devices/mt6763-tablet/port.py package-core-preview \
  --snapshot "$ORIGINAL_SNAPSHOT" --output "$FRESH_NATIVE_IMAGE" \
  --calibration-profile "$TOUCH_PROFILE"
```

Le builder refuse un autre DTB, microcode ou affichage, et l'essai refuse une autre unité sélectionnée. Le code natif revérifie les cinq points avant activation. Le rapport indique `build-profile` plutôt que de présenter ces points hérités comme une nouvelle mesure. La persistance sur le volume chiffré OGEN reste dépendante du pilote de stockage natif ; l'export hôte ne vaut pas installation durable.

Pour une nouvelle carte, enregistrer ses méthodes dans `Adapter.calibration_kinds`, son orchestrateur natif dans `Adapter.calibration_entry` et les tests réellement implémentés dans `native_tests`. L'interface ne contient aucune condition sur un modèle commercial et ne peut pas rendre un adaptateur inconnu exécutable.

## Regrouper les vérifications et les essais

Le catalogue initial comporte 65 contrats de tests, répartis en huit groupes : entrée, fondations, plateforme, entrées utilisateur, stockage, communications, multimédia/capteurs et intégration. Chaque groupe déclare ses dépendances et ses ressources nécessaires. Un adaptateur natif peut enchaîner les contrôles prêts pendant une même session, avec un contexte neuf et des traces identifiables. Aucun redémarrage par test n'est imposé par le plan.

Ces contrats forment un catalogue extensible, **pas 65 tests déjà implémentés pour tous les appareils**. Le rapport distingue `not-implemented`, `not-run`, les observations du système installé et les preuves historiques du profil. Une simulation CPU ne valide pas un contrôleur physique. Aucune de ces informations ne promeut automatiquement un appareil en production.

L'adaptateur T40 exécute actuellement dix contrôles hors matériel ensemble : intégrité de l'image/microcode, ressources de l'original exact, protocole PMIC, quatre configurations de transferts I²C courts, séquence complète de reset tactile et autotest de registre, relevé passif MSDC et portes d’horloge, commande de lecture EXT_CSD et FIFO MSDC, entrée du binaire exact en EL1/EL2, lecture du DTB par le LK exact et décompression par ce même chargeur. Les modèles exécutent les instructions originales des protocoles avec des entrées et réponses synthétiques ; ils ne valident pas les composants physiques.

Les déclarations de propriétaires des broches ne suffisent pas à établir leur configuration électrique. Le collecteur conserve aussi les fonctions de pinmux et, lorsqu'il existe, le relevé `mt_gpio` du pilote installé. Le diagnostic natif T40 groupe l'état des broches SDA/SCL, leur multiplexage avant/après, la lecture des champs PMIC du rail tactile et l'état brut du contrôleur I²C. Ces opérations restent dans son BSP ; aucune adresse MediaTek n'entre dans le noyau commun.

L'autotest tactile peut comparer quatre cas dans le même démarrage : diviseurs conservateurs ou ceux de l'original, avec ou sans lecture préalable. Chaque cas a son propre reset et un contrôleur neuf ; aucune erreur de transfert n'est masquée. Le registre volatile F0 doit relire la valeur écrite et la commande de reset doit être acquittée avant de sélectionner une configuration pour le chargement du microcode. Les cas, leur phase d'échec et l'état brut restent liés à la session. Le débit réel hérité du bootloader n'est pas déduit d'un simple nom de configuration.

Le journal natif T40 conserve 144 jalons et regroupe les mises à jour répétitives
d'animation et de contacts. L'extension du lot d'affichage coûte 384 octets de
jalons et 1 248 octets de console supplémentaires : la console pleine mesure
11 244 octets, dans les 16 Kio du transport USB. Le collecteur RAM historique
reste limité à 256 enregistrements ; le lecteur USB suit sa propre enveloppe,
sans tronquer la session. Le contrôle `native-usb-wire-roundtrip` compile le
journal et le protocole EP0 Rust réels puis fait recevoir et rejouer les 144
jalons par le lecteur Python de production. La capacité doit aussi correspondre
aux métadonnées de l'image. Ce contrôle n'accède à aucun périphérique.

```sh
python3 tools/device-lab/main.py verify --device mt6763-tablet \
  --image "$NATIVE_IMAGE" --snapshot "$ORIGINAL_SNAPSHOT" \
  --bootloader-image "$ORIGINAL_LK"
```

Les résultats sont écrits dans un nouveau `checks.json` privé. Les contrôles indépendants s'exécutent même si un autre échoue ; un contrôle dépendant est marqué bloqué.

Un rapport réussi contient les empreintes de l'image, des originaux, des sources de vérification, de l'interpréteur et du contexte d'exécution. Les entrées sont comparées avant et après les contrôles. `trial --checks "$CHECKS_JSON"` peut réutiliser ce rapport après recalcul de ces empreintes, sans refaire les mêmes modèles. Une image, un original ou un contrôleur de vérification modifié invalide cette réutilisation ; une suite incomplète est refusée. Il s'agit d'un cache local de contrôles, pas d'une attestation matérielle.

Un essai matériel est une commande explicite distincte :

```sh
python3 tools/device-lab/main.py trial --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --image "$FRESH_NATIVE_IMAGE" \
  --snapshot "$ORIGINAL_SNAPSHOT" --bootloader-image "$ORIGINAL_LK"
```

Cette commande relance d'abord les contrôles hors matériel puis remet l'exécution au workflow T40 déjà testé. **Sur cette tablette, l'essai écrit temporairement recovery**, démarre le diagnostic, collecte ses traces puis restaure et relit intégralement les partitions d'amorçage d'origine. Le signal USB et les manipulations nécessaires restent affichés en direct. L'image doit porter une nouvelle session ; une session déjà observée est refusée. Un essai interrompu se reprend avec `scripts/device.py probe-restore` et son journal. Aucune voie native de repli n'existe pour une carte sans adaptateur.

L'attente du retour USB dure par défaut dix minutes et se règle avec `trial --return-timeout 900` (de 60 à 1 800 secondes). Elle laisse le temps de retrouver l'accueil d'origine avant de rebrancher ; elle ne modifie pas les 45 secondes du diagnostic natif. Ce délai est conservé dans le journal de l'essai.

Après l'essai, les mesures se réinterprètent sans redémarrer ni reconnecter :

```sh
python3 tools/device-lab/main.py results --device mt6763-tablet --journal "$TRIAL_OR_RESTORE_JOURNAL"
```

Le normaliseur suit uniquement la chaîne locale et bornée des restaurations du même essai. Il récupère aussi les traces collectées pendant une reprise. La fraîcheur de session, la relecture de l'image de diagnostic et la restauration des originaux restent trois résultats distincts. Des traces récupérées tardivement ne deviennent jamais une relecture d'image qui n'a pas eu lieu. Les journaux acceptent jusqu'à 512 Kio pour conserver les essais regroupés ; une autre lignée ou un lien sortant du dossier privé est refusé.

Les constats normalisés distinguent alimentation absente, brochage incorrect, erreur de transfert, firmware non prêt et contacts à calibrer/intégrer à la HAL. Ils ne déclenchent aucune action. L'initialisation expérimentale T40 peut maintenant prendre un bail temporaire sur le rail partagé de 2,8 V : identité PMIC et tension vérifiées, seul bit d'activation modifiable, état d'origine restauré et tension jamais écrite. Les autres consommateurs du rail restent listés dans l'inventaire.

## Vérifier un profil et préparer le stockage natif

Après une calibration réussie, **Vérifier dans OGEN** réutilise le dernier profil validé de l’unité sélectionnée. La mire ne réapparaît pas. L’essai doit transmettre des appuis complets à la HAL, fonctionner pendant toute sa durée et terminer la restauration ; `touch-verification.json` conserve ce résultat séparément des mesures initiales. Un profil ne devient jamais une nouvelle calibration par simple réutilisation.

```sh
python3 tools/device-lab/main.py calibrate --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind touch --calibration-profile "$TOUCH_PROFILE"
```

Le même démarrage relève maintenant l’état du contrôleur eMMC dans l’environnement T40 : onze registres dont les offsets et accès 32 bits sont recoupés par exécution du premier tableau de dump du pilote original. Les portes CG1 des horloges HCLK/SCK sont vérifiées dans ses descripteurs exacts. Si HCLK est coupée, l’agent n’accède pas au périphérique. Il n’active aucune horloge, n’écrit aucun registre MSDC et n’émet aucune commande à la carte. Le bus, le FIFO de données, les partitions et le volume restent indisponibles comme pilotes de production. Ce relevé prépare leur implémentation ; il ne vaut ni lecture de blocs réussie ni persistance chiffrée.

La carte **Stockage** propose aussi une mesure explicite **Lire les informations eMMC**, séparée de la calibration du volume. Elle est disponible sur la T40 après un profil tactile mesuré. Le workflow construit une image avec le diagnostic CMD8/EXT_CSD activé, exécute les dix contrôles, collecte une seule lecture de configuration de 512 octets puis restaure les originaux. Le résultat `storage-info-result.json` exige une session fraîche, un transfert complet validé, une restitution de la configuration et une restauration relue. Le fichier `storage-info.json` reste exclusivement la métadonnée de l’image. Un échec n’autorise aucune relance automatique de commande carte. La capacité et les modes sont exportés ; les données temporaires sont effacées. Aucune commande d’écriture flash, lecture de fichiers ou propriété de volume n’est accordée.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind storage-info --calibration-profile "$TOUCH_PROFILE"
```

Les mesures natives sont enregistrées dans `lab_adapters.py` avec leur adaptateur de confiance et leurs prérequis propres. Un appareil inconnu conserve une mesure indisponible ; les descriptions matérielles ne peuvent ajouter ni exécutable ni option de commande.

La lecture eMMC distingue transfert terminé, contenu décodé et restauration vérifiée. Après un transfert de configuration complet et sans erreur contrôleur, le diagnostic conserve les 512 octets avant validation du format, même si celui-ci n’est pas encore reconnu. Le normaliseur exige tous les fragments de la même session et recoupe les champs résumés avec ces octets. La copie privée `storage-ext-csd.bin` permet d’examiner plus tard capacités, cache, modes, fiabilité et santé sans un nouveau démarrage ; son SHA-256 figure dans le résumé. Aucune donnée de secteur utilisateur n’y est lue. Les octets de travail Rust sont ensuite effacés.

Quand le système déjà installé l’expose, l’inventaire lit aussi `mmc_bus_state` et `mmc_card_config` : au plus quatre chemins debugfs prédéfinis, sans montage ni élévation. Une interface absente ou inaccessible reste indisponible. Les observations du système installé restent distinctes des mesures natives ; par exemple, le registre de largeur EXT_CSD peut renvoyer zéro alors que le contrôleur utilise huit bits, et ne doit pas déterminer seul la configuration du bus.

Une finalisation interrompue se reprend sans rejouer l’essai matériel :

```sh
python3 tools/device-lab/main.py probe-results --device mt6763-tablet \
  --kind storage-info --journal "$TRIAL_OR_RESTORE_JOURNAL"
```

Cette commande normalise le journal et produit les fichiers de mesure dans un nouveau dossier privé, sans accès USB. L’export interne est idempotent pour des octets identiques ; un fichier différent ou un lien symbolique est refusé. Le rapport de mesure ne remplace jamais les métadonnées de l’image. Un essai matériel automatique sans contact tactile indique « profil chargé, geste non échantillonné » et ne réclame pas une nouvelle calibration déjà validée.

## Vérifier la lecture et les partitions

**Vérifier les partitions** est un parcours natif distinct, encore expérimental pour la T40. Il prend automatiquement une référence en lecture seule sous le système installé, puis prépare une image et ses dix contrôles. Dans la session OGEN, il lit le MBR protecteur, les deux en-têtes GPT et les deux tables complètes. Sur la carte observée, cela représente 67 secteurs et 35 partitions dans un seul essai.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind storage-layout --calibration-profile "$TOUCH_PROFILE"
```

Le protocole Rust commun dans `devices/lab-agent` contrôle format, CRC des en-têtes et des tableaux, capacités, adresses, chevauchements et doublons d’identifiants de partitions. Il est sans allocation et reçoit un lecteur borné, indépendant du SoC. L’adaptateur T40 fournit CMD17, le watchdog, une limite totale de quatre secondes et les traces. Les secteurs de table restent dans les zones de métadonnées déclarées et vérifiées ; aucun fichier utilisateur n’est lu.

Le GUID disque des en-têtes T40 observés vaut zéro. Le BSP choisit explicitement une politique de diagnostic qui signale cette absence. Le protocole commun exige un GUID disque par défaut et vérifie toujours les GUID des partitions. Ce cas ne fournit aucune identité de volume ni autorisation d’installation.

Les CRC et le nombre de partitions natifs doivent correspondre à la référence du même appareil, conservée dans le journal. L’export `storage-layout-result.json` exige aussi la session fraîche, les lectures complètes, les restaurations du contrôleur, les 45 secondes et les originaux relus. Il se reprend avec `probe-results --kind storage-layout`, sans nouvel essai matériel. Une table vérifiée ne rend pas le pilote de volume disponible et ne déclenche aucune écriture.

Le [premier parcours complet sur la T40](evidence/2026-11-07-native-gpt-layout.json) a réussi : 67 lectures et 67 restitutions du contrôleur, 35 partitions et deux CRC `ce949110` recoupés avec la référence du même appareil. Les étapes suivantes restent l'espace d'essai explicitement borné, l'écriture durable et le volume chiffré.

L'atelier affiche le signal de débranchement pendant le démarrage expérimental, puis l'attente du retour USB. La présence USB est lue passivement pour l'appareil sélectionné, sans relancer ADB ni dévoiler son identifiant. Une fois les mesures récupérées, l'atelier demande de conserver le câble branché jusqu'à la restauration et à la relecture complète des originaux.

## Tester l'écriture sans choisir une partition à effacer

Le parcours expérimental T40 `storage-write` réserve un fichier privé de 16 Kio dans le cache du système installé. Un [agent Rust Linux ARM64](../../tools/device-lab/agents/linux-aarch64/README.md) construit localement le crée, le synchronise, le rend immuable et relève son unique étendue FIEMAP. Il refuse extents partagés, chiffrés, non alloués, en ligne ou non alignés. L'hôte compare les 16 Kio du fichier à ses secteurs bruts et recoupe périphérique, partition GPT et géométrie. Cela ne transforme pas `cache` en volume OGEN.

L'image embarque un plan immuable de 104 octets, lié à l'exemplaire et à sa calibration. Elle exige à nouveau les deux copies GPT, le GUID et les bornes de la partition, puis les préimages exactes des deux secteurs du fichier. Le registre natif autorise seulement trois CMD24 sur ces deux secteurs, 128 mots TX par commande et CMD13 avec l'adresse relative relevée. Cache carte désactivé, fin de programmation, compteurs et état contrôleur doivent être vérifiés avant un succès. Les dix contrôles précédents restent requis ; un onzième rejoue les instructions originales d'écriture et de statut.

Le premier secteur est modifié, relu puis restauré. Le second reçoit un marqueur et est relu ; après le reset prévu, l'hôte contrôle ce marqueur, les octets de garde et le fichier entier avant de supprimer son inode exact. `storage-write-result.json` n'est positif qu'après ces contrôles et la restauration relue des originaux. Ce test ne valide ni coupure d'alimentation, ni volume système, ni coffre chiffré.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind storage-write --calibration-profile "$TOUCH_PROFILE"
```

Pour préparer et vérifier l'image avant la disponibilité de l'observateur, le BSP offre `lab_calibrate.py --probe storage-write --prepare-only` avec les mêmes snapshot, bootloader et profil. L'action ordinaire consomme ensuite ce plan unique après revalidation des empreintes. Elle ne réalloue pas le fichier ni ne reconstruit l'image acceptée.

Une interruption conserve le journal de restauration et le manifeste privé du fichier. Terminer d'abord `scripts/device.py probe-restore`, puis reprendre la comparaison et le nettoyage sans nouveau démarrage natif :

```sh
python3 devices/mt6763-tablet/storage_fixture.py \
  --serial "$DEVICE_SERIAL" --journal "$TRIAL_OR_RESTORE_JOURNAL"
python3 tools/device-lab/main.py probe-results --device mt6763-tablet \
  --kind storage-write --journal "$TRIAL_OR_RESTORE_JOURNAL"
```

Une préparation abandonnée avant l'essai se nettoie avec `storage_fixture.py --serial "$DEVICE_SERIAL" --manifest "$FIXTURE_MANIFEST"`. Les opérations restent limitées au fichier de nonce et à sa cartographie enregistrée ; aucune réparation brute de partition n'est exécutée.

Le [parcours T40 du 8 novembre](evidence/2026-11-08-native-file-write.json) est validé sur matériel : trois écritures, fin de programmation et restitution du contrôleur à chaque fois, marqueur persistant après reset, fichier et octets de garde conformes, puis retrait du fichier. Les originaux sont entièrement relus conformes.

Après l'écriture de l'original, un délai de réponse à `fastboot reboot` déclenche désormais une observation du transport. Si l'appareil a quitté Fastboot, le laboratoire attend le système normal. S'il répond encore, son identité et sa géométrie sont revérifiées avant une seule nouvelle demande de redémarrage. Cette reprise n'envoie aucun flash supplémentaire et ne marque pas la restauration comme réussie avant les empreintes complètes de boot/recovery.

## Qualification du stockage chiffré natif

Le parcours `storage-volume` regroupe le pilote `BlockDevice`, les barrières de durabilité et le véritable stockage chiffré OGEN. Une variante du helper Rust crée un nouveau fichier privé de 1 Mio avec deux gardes de 4 Kio, reçoit le volume vide formaté sur le PC, le synchronise et le rend immuable. La cartographie et tous les octets sont relus avant l'essai.

Le BSP revalide les deux GPT, l'entrée exacte, les gardes et le SHA3-256 du volume initial avant d'accorder un bail non clonable. Le pilote adresse seulement cette étendue, ferme les accès après une erreur matérielle et confirme l'état de la carte à chaque barrière de commit. Son cache doit rester désactivé. Le test crée un coffre gen-cypher v7 avec un identifiant public de laboratoire, commet deux générations chiffrées et les authentifie après remontage. Une identité d'objet ou une révision incorrecte doit être rejetée.

Après reset, l'hôte compare le fichier à son étendue brute, vérifie les gardes et déchiffre le volume avec le même code Rust. Il retire seulement l'inode enregistré, après restauration et relecture des originaux. Le test ne constitue ni une installation permanente ni une validation de coupure d'alimentation ; userdata et les partitions firmware sont exclus de ce parcours.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind storage-volume --calibration-profile "$TOUCH_PROFILE"
```

La préparation séparée utilise `lab_calibrate.py --probe storage-volume --prepare-only` avec les mêmes snapshot, bootloader et calibration que les autres tests. Le lancement consomme cette préparation après revalidation, sans reconstruire une autre image. Après interruption, restaurer d'abord les originaux, puis terminer sans nouvel essai natif :

```sh
python3 devices/mt6763-tablet/storage_volume_fixture.py \
  --serial "$DEVICE_SERIAL" --journal "$TRIAL_OR_RESTORE_JOURNAL"
python3 tools/device-lab/main.py probe-results --device mt6763-tablet \
  --kind storage-volume --journal "$TRIAL_OR_RESTORE_JOURNAL"
```

Une préparation abandonnée avant démarrage se nettoie avec `storage_volume_fixture.py --serial "$DEVICE_SERIAL" --manifest "$FIXTURE_MANIFEST"`.

## Retour natif au chargeur

Le parcours `boot-return` prépare le futur essai de démarrage autonome. Après 45 secondes dans OGEN, le BSP peut demander Fastboot par le seul bit RTC du chemin de redémarrage d'origine. `boot_mode_check.py` rejoue hors matériel les instructions exactes qui choisissent ce bit, conservent les autres champs et valident le déclencheur. Le pilote Rust vérifie le PMIC, les délais et la relecture ; il ne possède aucune API de registre arbitraire. Ce comportement est absent du mode d'aperçu normal.

L'image porte un marqueur de mode et exige un contrôle RTC supplémentaire. Le laboratoire doit voir disparaître le Fastboot initial et attendre le contrat de 45 secondes avant d'accepter un retour. Il vérifie ensuite le même chargeur, restaure l'original et récupère les marqueurs OGEN conservés après le démarrage normal. Cette route ne prétend pas relire l'image expérimentale déjà remplacée. Son succès exige une session native fraîche, le marqueur RTC, le retour Fastboot effectivement observé et les originaux relus conformes.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind boot-return --calibration-profile "$TOUCH_PROFILE"
```

`lab_calibrate.py --probe boot-return --prepare-only` permet de vérifier l'image avant le signal. Pour ce parcours, reconnecter l'USB lorsque **FASTBOOT** apparaît ; le laboratoire s'occupe ensuite de la restauration et du démarrage normal. La sélection manuelle de Fastboot après un échec reste une récupération, jamais une preuve que le retour natif a fonctionné.

Le [retour RTC du 8 novembre](evidence/2026-11-08-native-fastboot-return.json) est confirmé sur matériel. La carte « Démarrage et récupération » regroupe cette mesure et la qualification du démarrage normal.

## Essai depuis la partition de démarrage normale

`normal-boot` teste le noyau commun depuis `boot`, avec une session fraîche, un conteneur normal vérifié par le code LK exact et un retour Fastboot déjà qualifié. Le retour RTC est préarmé après la MMU avant l'initialisation de l'UI, une seule tentative par boot. L'essai reste limité à 45 secondes. Il ne formate pas le volume utilisateur et conserve le recovery original.

Son journal et son écrivain sont distincts du parcours recovery : aucun argument de partition n'est accepté. Les douze contrôles requis comprennent le contrat de conteneur normal et la sauvegarde boot exacte. L'original est restauré même après une réponse de flash incertaine. La restauration n'est terminée qu'après relecture intégrale de boot et recovery ; les marqueurs natifs sont récupérés ensuite.

```sh
python3 tools/device-lab/main.py probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --kind normal-boot --calibration-profile "$TOUCH_PROFILE"
```

Préparation séparée : `lab_calibrate.py --probe normal-boot --prepare-only`. Une restauration interrompue se reprend avec son journal exact :

```sh
python3 devices/mt6763-tablet/normal_boot_trial.py \
  --serial "$DEVICE_SERIAL" --snapshot "$TABLET_SNAPSHOT" \
  --journal "$NORMAL_BOOT_JOURNAL" --wait-seconds 900
```

L'atelier conserve les preuves natives réussies par exemplaire et par mesure ; un essai de démarrage ne supprime plus la validation du stockage. Chaque preuve conserve l'empreinte de sa propre image. Les résultats d'un autre exemplaire sont exclus. Les instructions USB sont testées séparément : une restauration active demande toujours de garder le câble branché, et un retour Fastboot ne demande pas d'attendre l'ancien accueil.

```sh
node --test tools/device-lab/test_session.mjs
```

## Écart de géométrie annoncé par le chargeur

Le 8 novembre, le même exemplaire a annoncé 22 794 976 768 octets pour userdata
via Fastboot, contre 22 796 025 344 octets dans les deux GPT contrôlées en natif.
L'écart est exactement de 1 Mio ; sa cause n'est pas attestée. Le relevé est
conservé au journal d'installation. Comme seul boot est écrit par Fastboot,
l'annonce de userdata n'accorde aucune limite ni permission d'écriture : le
pilote Rust impose capacité, deux GPT, partition et préimage avant le préfixe.

## GPU natif

L'[audit GPU séparé](GPU.md) conserve les déclarations contradictoires,
les prérequis électriques et les étapes encore non qualifiées. Il s'exécute
hors ligne, sans modifier l'OGEN installé ni son volume chiffré.

## Diagnostics après installation

Une unité dont le volume appartient à OGEN utilise `owned-probe`. Les anciens
essais qui restaurent le système d'origine restent interdits sur cette unité.
Le premier type enregistré est `gpu-dependencies` : relevé groupé en lecture
seule, visible pendant 45 secondes puis retour Fastboot. Il ne lit pas GPU_ID
et n'active pas le rendu GPU ; [GPU.md](GPU.md) décrit sa portée exacte.
`gpu-identity` utilise le même parcours avec une activation temporaire bornée,
lecture d'identité, arrêt du GPU et restitution du rail ; aucun job, DMA GPU ni
changement de tension/fréquence. Son écran affiche aussi les capacités brutes.
Le bilan v2 vaut `00000003` uniquement si lecture, arrêt des domaines et
restitution du rail ont réussi. En cas d'échec d'arrêt, le registre et sa dernière
valeur sont visibles. Les traces peuvent être décodées par `gpu_result.py` ;
une identité valide ne qualifie jamais à elle seule le rendu accéléré.

`gpu-reset` ajoute le relevé de 41 propriétés et deux soft-resets successifs,
avec vérification de leur stabilité. Ses commandes GPU restent limitées au
masquage, à l'acquittement et au reset ; il n'active pas les interruptions CPU,
les jobs, la MMU GPU ou le DMA. L'écran doit présenter **`00000003`** à la fois
sur « Reset » et « Arrêt / alimentation ». Le détail des capacités tient sur
le même écran. Une photo conserve le résultat, les valeurs et la session ; les
17 contrôles hors ligne ne sont pas présentés comme un essai matériel réussi.
Utiliser `--kind gpu-reset` dans les mêmes commandes pour ce diagnostic.

`gpu-irqs` ajoute deux événements GPU reçus par le handler IRQ du noyau après
le reset masqué. Il exige 19 contrôles (dont la polarité MediaTek exacte) et affiche trois bilans : Reset `00000003`,
IRQ `00000203`, Arrêt `00000003`. Il conserve la route INTID 290 d'origine et
ses champs propres, puis les restitue. Les IRQ jobs/MMU et le DMA restent hors
de cet essai. Le parcours Fastboot et le rollback OGEN sont identiques.

`gpu-memory` ajoute deux activations/révocations d'AS0 vide, avec une réserve
privée de 16 Kio, sans job ni page de données GPU mappée. Il exige **20 contrôles**,
dont l'exécution hors ligne de la sélection de format MMU et de ses commandes
dans le noyau sauvegardé exact. Les résultats attendus sont Mémoire `00000207`,
IRQ `00000203`, Arrêt `00000003`. Le préfixe de session figure en haut à droite.
En cas d'échec, conserver aussi Phase / arrêt, Registre et Valeur. Ce diagnostic
teste les registres d'AS0, le cycle L2 et les gardes CPU ; il ne prouve pas encore
une traduction mémoire effectuée par le GPU, la visibilité CPU/GPU, les IRQ
JOB/MMU ou le rendu. Utiliser `--kind gpu-memory` dans les commandes ci-dessous.

`gpu-dma` prolonge ces contrôles avec un job Null puis deux écritures immédiates
64 bits, sans shader ni surface graphique. Une réserve séparée de 32 Kio contient
quatre tables legacy, une page de commandes et une page de résultats ; seules
ces deux dernières sont mappées dans l'espace GPU. Les valeurs dépendent de la
session ; la page résultat commence avec leurs compléments. Le diagnostic exige
**21 contrôles hors ligne**, dont les PTE, les commandes JM et les errata
sélectionnés par le noyau exact, et le format v6 de l'archive Mesa épinglée.

Les résultats attendus sont DMA `0000030F`, Mémoire `00000207`, Arrêt `00000003`.
En cas d'échec, conserver aussi Phase, Registre, Valeur, Statut job, Faute MMU
et Adresse LO/HI. La session est en haut à droite et les résultats relus/attendus
au-dessous. Le test attend les complétions, vidange la plage MMU et les caches,
éteint les shaders, retire AS0 puis éteint L2 selon leur ordre de dépendance ; un travail
incertain retient ses pages et l'alimentation jusqu'au retour Fastboot armé.
Les IRQ JOB/MMU, les fautes de permission et le rendu restent à qualifier.
Utiliser `--kind gpu-dma` dans le même parcours, toujours avec rollback OGEN.

`gpu-clear` exécute d'abord toute la séquence DMA, puis réutilise sa réserve
uniquement après comparaison, vidange, révocation et extinction réussies. Deux
surfaces RGBA8 de 17×17 et 13×19 pixels sont dessinées hors écran par des jobs
Fragment, avec couleurs complémentaires liées à la session. Le CPU compare les
**536 pixels**, le padding des lignes, les tables, descripteurs, espaces entre
surfaces et gardes. La version 2 expose les géométries exactes dans sa trace ;
le laboratoire refuse de déduire ces contrôles d'un ancien résultat v1. Aucun
shader, tiler, pixel d'application ou scanout n'est fourni au GPU. Le budget
reste 32 Kio, deux pages de données mappées, sans tampon plein écran ajouté.
Le laboratoire exige un **22e contrôle**, contre le format v6 épinglé, en plus
des contrôles DMA. L'image permanente refuse ce mode expérimental.

Résultats attendus : **Pixels `0000030F`, DMA `0000030F`, Arrêt `00000003`**.
Les mêmes champs d'erreur et l'offset « Écart mémoire » permettent de localiser
un échec. Les traces `290` à `298` sont distinctes du résultat DMA `280` à `288`.
Une couleur correcte seule ne valide ni les shaders, ni le rendu de l'interface,
ni les IRQ JOB/MMU, ni la sécurité des fautes. Utiliser `--kind gpu-clear` dans
le même parcours ; conserver chaque observation dans le dossier de l'essai.

`gpu-job-irqs` ajoute six interruptions CPU distinctes à ces deux lots, avec
restauration de la route et de la polarité JOB. Le résultat attendu dans le
rapport USB est `job_interrupt_probe.code = 00000603`, DMA et pixels `0000030f`.
Une interruption seule ne valide pas les pixels ; les six événements et toutes
les comparaisons doivent réussir dans la même session. Le bilan `2a0..2a5`
reste distinct de GPU/control `260..267`. L'image reste temporaire, sans coffre
ni stockage, et exige l'oracle supplémentaire `original-gpu-job-irq-abi`.

`gpu-mmu-faults --usb-results` sélectionne une branche distincte : DMA valide,
écriture vers une garde non mappée, écriture vers une page en lecture seule,
puis DMA valide après récupération. Elle n'active pas les pixels ou JOB IRQ.
Le rapport `mmu_fault_probe` conserve les deux défauts, leur adresse, le statut
de tâche, les gardes et le contrôle positif. Les résultats attendus sont
`code=00000203`, deux cas à `0000030f` et un contrôle positif à `0000030f`.
La page interdite doit rester inaccessible ; un résultat absent ou incertain
arrête le lot et conserve sa mémoire jusqu'au reset. L'oracle
`original-gpu-fault-abi` vérifie aussi l'encodage des accès et l'arrêt spécifique
à la séquence. Aucun de ces résultats ne qualifie par déduction les shaders,
les permissions d'exécution ou la présentation de l'OS.

Après `source scripts/env.sh`, préparer l'image et tous ses contrôles hors ligne :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-dependencies --step prepare --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL" --calibration-profile "$TOUCH_PROFILE"
```

La préparation produit `state/devices/mt6763-tablet/gpu/<session>/plan.json`.
Elle peut s'effectuer pendant la confirmation visuelle du retour d'OGEN, si la
restauration de son image exacte a déjà été acquittée. Le lancement reste bloqué
jusqu'à cette confirmation, sauf dans le parcours explicite `--stay-fastboot`
décrit ci-dessous ; préparer une image n'ouvre aucune connexion USB.
La tablette doit ensuite être en Fastboot. Le lancement vérifie de nouveau
l'image, les contrôles, l'unité sélectionnée et la restauration OGEN enregistrée :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-dependencies --step start --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL" --plan "$GPU_PLAN"
```

Débrancher uniquement au signal `UNPLUG_USB_NOW`, relever le code et la session
affichés, puis rebrancher après le retour Fastboot. Le laboratoire conserve aussi
les valeurs brutes dans la trace RAM, sans prétendre disposer d'un transport USB
OGEN permettant déjà de les télécharger. Une observation visuelle peut être
enregistrée avec `--step observe --session <8 hex> --receipt <8 hex>`.

Restaurer ensuite l'OGEN enregistré, y compris après une interruption du test :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-dependencies --step restore --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL"
```

Débrancher au signal de redémarrage ; après observation d'OGEN, terminer avec
`install --device mt6763-tablet --serial "$TABLET_SERIAL" --step confirm
--journal "$INSTALL_JOURNAL" --observed-running`. Une écriture confirmée par
Fastboot ne remplace jamais l'observation du démarrage.

Pour enchaîner les diagnostics, ajouter `--stay-fastboot` à `--step restore`.
Le laboratoire réécrit le dernier OGEN connu dans BOOT, archive l'essai et reste
en Fastboot avec l'USB connecté. La phase `owned_probe_restored_fastboot` autorise
la préparation et le lancement de l'essai suivant après revalidation complète.
Elle n'affirme pas qu'OGEN vient de démarrer. Le diagnostic n'est donc pas laissé
dans BOOT entre les essais, même si le PC est arrêté.

Pour revenir à OGEN une fois les essais terminés, sans nouvelle écriture BOOT :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --kind gpu-identity --step resume --serial "$TABLET_SERIAL" \
  --journal "$INSTALL_JOURNAL"
```

Débrancher au signal, puis confirmer l'interface comme ci-dessus. Une réponse
USB perdue pendant `resume` laisse une intention durable, reprenable seulement
si le même appareil est encore en Fastboot ; elle n'autorise pas un nouvel essai.
Chaque lancement possède un identifiant de tentative distinct de la session de
l'image : répéter un binaire accepté ne réécrit pas les observations précédentes.

Le diagnostic `gpu-shaders` réutilise ce même parcours avec `--usb-results`.
Il requiert les contrôles `pinned-gpu-flat-fragment-abi` et
`original-gpu-job-irq-abi`, une image marquée explicitement et la réservation
supplémentaire de code de 12 Kio. Son interprétation attend deux surfaces magenta,
536 pixels exacts, le code intact et six IRQ JOB ; un succès d'effacement seul
est refusé. Il reste distinct des anciens lots `gpu-clear`, `gpu-job-irqs` et
`gpu-mmu-faults`. Voir [le premier fragment vérifié](GPU.md#premier-fragment-de-confiance--vérifié-sur-la-tablette).

`gpu-textures` reprend ce parcours et ajoute une capacité distincte de lecture
des textures publiques. Il vérifie les coordonnées interpolées, les paramètres
UBO et 536 pixels variables ; il ne lance aucun tiler ni scanout. Sa réserve
totale est de 64 Kio et son schéma de résultats version 2 est distingué du
fragment constant. Le contrôle `pinned-gpu-sampled-fragment-abi` s'ajoute aux
contrôles existants avant admission. Voir [sa portée mémoire et ses mesures](GPU.md#textures-interpolation-et-paramètres--vérifiés-sur-la-tablette).

`gpu-effects` utilise le même propriétaire et une capacité distincte, avec le
contrôle `pinned-gpu-compositor-effects-abi`. Il regroupe les vrais fragments de
composition et de flou, dans les mêmes 64 Kio. Son rapport version 3 distingue
découpage/opacité, flou horizontal et erreur RGB maximale ; la présentation reste
non qualifiée. Cette branche ne peut pas être déclarée implicitement comme
`gpu-shaders` ou `gpu-textures`, ni entrer dans une image permanente. Voir
[le contrat de comparaison et les résultats matériels](GPU.md#composition-et-flou-du-système--vérifiés-hors-écran-sur-la-tablette).

`gpu-materials` regroupe les fragments système de dégradé arrondi et de verre,
avec `pinned-gpu-compositor-materials-abi` et une capacité séparée. Le schéma 4
contrôle 536 pixels publics, son erreur RGBA bornée et ses fragments rejetés
exacts. Le budget reste 64 Kio ; aucun tiler ou affichage permanent n'est
autorisé. La [référence et ses limites](GPU.md#dégradés-arrondis-et-réfraction--préparation-hors-ligne)
restent distinctes d'une preuve matérielle. La collecte USB et la restauration
utilisent le même parcours `owned-probe`, sans commande de flash parallèle.

`gpu-raster` soumet les vrais sommets, le tiler puis les fragments à une cible
publique hors écran. Après l'OOM du premier essai à 16 Kio, la révision 2 utilise
un tas fixe de 512 Kio et un reçu v7 avec curseurs après retrait. Le Lab distingue
ce reçu du v6 historique, refuse budget ou curseurs incohérents et conserve
un OOM comme échec, sans augmenter automatiquement le tas ni relancer le GPU.
Voir [le budget, l'essai matériel et les protections](GPU.md#premier-essai-raster-et-budget-corrigé).
Cette mesure ne qualifie toujours ni présentation, ni cadence, ni installation
permanente du compositeur.

## Scènes OGEN et préparation de la mise à jour complète

`owned-probe --kind native-scene --usb-results --short-usb` regroupe le vrai rendu des vues OGEN, les trois profils, les révocations et la restauration du GPU dans un démarrage de vingt secondes. Le rapport lié à la session distingue les images acceptées, l'effacement et la fermeture électrique. Le premier parcours complet a réussi ; les [mesures et limites](GPU.md#campagne-de-scènes-validée-sur-la-tablette) restent séparées de l'admission permanente.

La préparation d'une mise à jour réutilise le volume existant et ne réenrôle pas l'appareil :

```sh
source scripts/env.sh
python3 tools/device-lab/main.py install --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --step prepare-update --graphics native \
  --journal "$INSTALL_JOURNAL" --calibration-profile "$TOUCH_PROFILE"
```

Les images, descripteurs possédés, contrôles et plans sont rangés sous `state/devices/mt6763-tablet/updates/`. Le plan déclare explicitement `installation_admitted: false` et l'exigence `permanent`. La commande ne transmet rien par USB. Une perte de transport ou une restauration non relue conserve son obligation de récupération ; le diagnostic générique `connection` permet de distinguer bus masqué, mode déclaré et déconnexion sans lancer ADB ni toucher aux autres USB.

Le même `qualify-local --plan .../plan.json` accepte désormais un plan de mise
à jour permanente. Le vérificateur commun relit le journal, les originaux et
le retour réservé ; `update_qualification.py` contrôle le mode standalone, le
volume inchangé et l'accord entre GPU, recharge et garde Recovery. Les contrôles
d'installation lient aussi `owned-prefix.img`, `ownership.bin` et les scénarios
de reprise de `native_update.py`. Le contrôle commun `storage_model_check.py`
exécute les quatre tests de coupure d'ObjectStore : 135 points d'interruption
transactionnelle, erreur de barrière finale, corruption et refus du formatage
implicite. Il utilise uniquement des disques en RAM et qualifie le modèle de
stockage, jamais une coupure électrique physique. L'évaluation de `safety` ne lance aucun
compilateur, helper ni accès USB.

Ce dossier établit seulement les faits hôte effectivement contrôlés. Il ne
transforme ni une compilation ni une courte campagne de diagnostic en essai
prolongé du système permanent. Les mesures matérielles gardent leur image,
leur date et leur portée ; les exigences absentes restent visibles. Il n'est
pas nécessaire de recommencer les essais élémentaires du GPU pour construire
ce dossier. Une modification de l'image, de ses contrôles, du volume réservé
ou une opération incertaine invalide sa relecture.

Pour ce dossier, un état « charge terminée » cohérent sous Recovery reste une
preuve d'alimentation du système de référence. Il ne devient pas un défaut de
batterie parce que le candidat n'a pas de minuterie de diagnostic. Les bornes
de courant, température et stabilité ne changent pas : le contrôle se limite
à la référence et ne fournit aucune extension de plage à la prochaine lecture
Fastboot. La recharge/protection native, la réserve récente et l'essai prolongé
restent des exigences distinctes. Les diagnostics USB gardent leurs propres
conditions de durée ; aucun argument CLI ne peut choisir cette interprétation.

# Qualification du système complet

Le parcours `system-soak` prépare désormais un programme de release complet et
deux variantes de son bloc de lancement immuable. Le symbole de 64 octets doit
appartenir à un segment ELF R--, hors code et données modifiables. Le vérificateur
compare tous les segments chargés à l'ELF conservé, puis tous les octets des
payloads ; seuls les deux octets mode/complément peuvent différer. Aucun registre,
pilote, shader, descripteur de volume ou instruction ne peut être remplacé par
cette dérivation. Cette équivalence contrôlée permet de rattacher les mesures
au programme installé ; une simple égalité des sources ne le permet pas.

Le mode supervisé mesure trois fenêtres de 180 secondes (écran actif, veille,
réveil), puis 60 secondes dans le superviseur de recharge terminal. Le délai
global depuis le démarrage est 660 secondes, export compris. Le volume déjà
possédé est réellement monté ; ni enrôlement ni formatage ne sont compilés dans
ce programme. Les entrées UI et console restent sans action pendant cet essai,
afin de maintenir le coffre fermé. Les compteurs tactiles conservent seulement
des quantités. Le rapport public n'est exporté qu'après la fermeture normale du
service et du stockage, le retrait GPU et la remise du chargeur. Une fin
incomplète retourne au Recovery sans ouvrir ce transport.

Le même programme peut ensuite exercer une panne avant initialisation des
services : le mode `boot-fault` utilise le `halt` commun immédiatement après
l'armement du garde Recovery et la lecture du bloc immuable. Il ne configure
pas le watchdog et n'ouvre ni volume ni export USB. Le retour est observé sur
le port et l'unité sélectionnés, puis confirmé par l'opérateur. Il ne constitue
pas une preuve d'attestation matérielle ou de résistance à un firmware corrompu.

L'observation étendue conserve tous les échantillons et leur plus grand écart,
avec au plus 256 échantillons par fenêtre dans le budget existant de 256 octets.
Les bornes de capteurs, délais de bus et protections du chargeur sont conservés.
La réserve d'accès USB temporaire peut durer 900 secondes pour recevoir le
rapport après les 600 secondes de mesure et le démarrage. L'ancien maximum de
600 secondes expirait avant cet export. Ce bail garde le port, les sessions et
l'inode sélectionnés ; il ne crée aucune règle permanente. Les alternatives
étaient une nouvelle authentification en cours d'essai ou un rapport tronqué.

Une réussite est limitée à cette charge, ce profil et cette durée. Elle ne
garantit pas l'absence de toute régression. Le mode permanent désactive la
supervision, ses actions automatiques et l'export ; les contrôles d'admission
restent requis avant son installation. Les preuves sont rejouées depuis les
captures brutes, liées à l'unité, au programme, au mode et à la tentative. Un
essai plus récent échoué ne peut être remplacé par une ancienne réussite.

Le diagnostic `runtime-trial` rassemble l'interface réellement exécutée par le
noyau, le GPU, les entrées, la veille et le service de recharge résident. Il
succède aux campagnes de scènes et de charge isolées déjà mesurées. Son rapport
USB compare trois fenêtres (allumé, veille, réveillé), conserve le nombre
d'images acceptées par le scanout et vérifie les fermetures du GPU et du chargeur.
Il ne mesure pas des FPS physiques et n'ouvre aucun volume utilisateur.

Préparation hors ligne dans un nouveau dossier propre à l'unité :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --journal "$INSTALL_JOURNAL" --step prepare \
  --kind runtime-trial --usb-results --calibration-profile "$TOUCH_PROFILE" \
  --output "$NEW_TRIAL_DIRECTORY"
```

La durée de 45 s, le service résident et le retour Fastboot sont liés à l'image
exacte. `--short-usb`, un accès stockage, l'enrôlement ou les marqueurs d'une
installation permanente sont incompatibles. La campagne existante gère ensuite
les admissions, la capture automatique et la reprise. Un succès borné reste
distinct de la qualification prolongée de l'image destinée à l'installation.

La version 2 ajoute une quatrième fenêtre : à 26 s, la demande d'arrêt traverse
la fermeture normale du service et du GPU, puis entre dans le superviseur de
recharge sans interface. Après huit secondes, le chargeur est fermé avant
l'export USB. Le plafond de 45 s et les limites électriques restent identiques.
Les quatre fenêtres occupent au plus les 256 octets déjà réservés. Huit octets
de compteurs cumulés conservent mesures/réarmements lorsque le propriétaire sain
reprend après l'arrêt refusé par le PMIC en présence du câble.
Le décodeur exige l'ordre entrée/mesure/sortie et un courant de recharge positif
dans cette quatrième fenêtre. Il conserve la lecture des preuves de version 1
sans leur attribuer un résultat de recharge sans interface.

Le décodage conserve l'ordre des transitions de rétroéclairage. La couverture
noire préparée pour le redémarrage ne remplace pas la mesure du réveil, et un
réveil anticipé pendant la fenêtre de veille reste un échec. `owned-probe
--step replay` permet de corriger une interprétation sur la capture brute déjà
reçue, sans nouveau transfert : le rapport d'origine reste immuable et le
nouveau rapport dérivé est nommé par son empreinte. Ce rejeu n'ajoute aucune
observation matérielle et ne qualifie pas une autre image.

L'acceptation d'une image dotée du service de recharge résident inclut désormais
`bounded-charge-only-lifecycle` : décodage borné du mode firmware et tests de la
politique commune de recharge sans interface. Ce contrôle reste hors ligne.
Le chemin de mise à jour accepte le Fastboot restauré après vérification de
l'acquittement exact ; il ne demande plus de redémarrer l'ancien OGEN uniquement
pour le revoir. L'admission permanente et les obligations de restauration
restent vérifiées avant tout transfert.

Le rapport du système complet expose aussi `publication_timing`, si les deux
traces correspondantes sont présentes. Il conserve nombre, somme, minimum et
maximum de l'intervalle demande de changement/reprise OVL confirmée ; les
valeurs sont distinctes d'une mesure de présentation physique. Une paire
incomplète, dupliquée ou incohérente invalide le bilan. Les anciens rapports
restent lisibles avec ce champ absent, sans leur inventer ces mesures.
Un succès fonctionnel peut coexister avec un défaut visuel signalé par
l'opérateur : celui du parcours runtime06 reste explicitement ouvert.

La version 3 du rapport exige en plus le cycle ordonné du garde RTC Recovery :
armement au démarrage, libération après fermeture, réarmement avant la recharge
sans interface et garde encore armé avant l'export. Une trace absente,
dupliquée, désordonnée ou en erreur invalide cette partie du résultat. Ce cycle
ne vaut pas observation d'un retour autonome provoqué par le watchdog ; le
rapport conserve explicitement cette preuve manquante. Le contrôle hors ligne
`original-rtc-recovery-guard` lie l'image, les modèles et les deux firmwares
épinglés. Les images du système vérifient le garde Recovery à leur démarrage
GPU, tandis que les sondes isolées vérifient leur route Fastboot.

Le diagnostic distinct `runtime-recovery` termine ce même parcours par un
arrêt du noyau (`halt` commun, interruptions masquées), sans commande de
redémarrage et sans réarmer le watchdog. Le garde RTC reste armé. Les 45 s
d'exécution incluent la fermeture GPU/chargeur et l'export USB ; le watchdog
hérité doit ensuite réinitialiser le SoC en au plus 20 s. Sa configuration
reste inchangée. Le contrôle `original-watchdog-recovery-contract` exécute les
setters du noyau de référence dans un modèle et refuse un watchdog désactivé,
limité aux IRQ ou dont la période sort du contrat. L'image permanente refuse
explicitement le marqueur d'injection de panne.

La préparation utilise la commande ci-dessus avec `--kind runtime-recovery`.
Après `qualify-local`, l'exécution passe par `owned-probe --step run`. Le Lab
conserve la capture native et observe passivement le retour ADB du même numéro
de série sur le même port, sans commande de reset après le lancement. Il reste
alors en Recovery ; la restauration BOOT et celle de la politique USB restent
en attente dans le journal. L'opérateur doit confirmer le Recovery d'origine
et l'absence de manipulation pendant le retour :

```sh
python3 tools/device-lab/main.py owned-probe --device mt6763-tablet \
  --serial "$DEVICE_SERIAL" --journal "$INSTALL_JOURNAL" \
  --kind runtime-recovery --step confirm-recovery --session "$TRIAL_SESSION" \
  --recovery-observation recovery-without-intervention
```

Cette confirmation relit l'enveloppe brute, les empreintes et l'observation
du transport. Les réponses `not-recovery`, `intervened` et `uncertain` conservent
l'échec ou l'incertitude. Elle ne transforme pas une simple énumération ADB en
preuve du firmware, ne ferme pas la restauration et n'accorde aucune admission
permanente. Sa portée est l'image de diagnostic exacte après fermeture du
runtime ; une panne antérieure à l'armement RTC n'est pas testée. Après cette
observation, le retour manuel vers Fastboot permet `--step restore
--stay-fastboot`, puis la relecture prévue du retour réservé.
