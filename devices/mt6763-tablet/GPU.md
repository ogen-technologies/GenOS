# Qualification GPU — MT6763 / T40

GPU19 (`adeed017…abe8d`) est installé, volume chiffré conservé, après admission
des 19 exigences. L'utilisateur confirme le démarrage, le tactile et une nette
amélioration, avec un passage noir résiduel observé à l'ouverture du menu
d'alimentation depuis l'accueil. Cette observation est enregistrée ; GPU19
devient le retour de la mise à jour suivante. L'essai prolongé de GPU19 a enregistré 603 mesures de batterie,
464 présentations acceptées et 54 alimentations du watchdog ; le retour autonome
a été détecté à 724,924 s. Le secours avant les services a rejoint Recovery en
65,697 s. Les deux retours et la stabilité avant/après veille sont confirmés par
l'utilisateur. Ces observations ne remplacent pas le contrôle des interactions.

GPU20 est préparé hors ligne pendant l'absence de l'utilisateur. Il conserve
le flou public lors de l'ouverture du menu, sans supprimer les effacements
privés, prépare au plus une scène transactionnelle pendant la progression du
backend, et permet le rendu dans une troisième sortie pendant la retraite des
deux lecteurs d'affichage. Les gestes utilisent l'heure de collecte ; les
échéances de sécurité et les départs d'animation restent à l'heure de traitement.
La candidate à reprendre est
`state/devices/mt6763-tablet/updates/release-qualification-20261113-20-r4/`.
Les variantes précédentes de GPU20 n'ont jamais été envoyées à la tablette.
Les quatre variantes finales passent chacune les 46 contrôles d'image ; leurs
octets exécutables sont identiques, seuls deux octets de politique de lancement
diffèrent. Le bilan complet est dans `artifacts/gpu20/offline-summary.json`.

Les pixels des douze scènes comparées sont identiques à GPU19 dans leurs
régions stables ; les 37 parcours interactifs QEMU passent. Deux ouvertures du
menu déclenchent un calcul de flou au lieu de trois. Les étapes chronométrées
communes coûtent toutefois 4,1 % de plus en moyenne sous QEMU ; aucun gain de
FPS physique n'est encore démontré. Les mesures, leurs limites et les budgets
sont dans les [contrats d'efficacité](../../docs/performance-contracts.md#préparation-gpu-et-mouvements-horodatés-gpu20).
La qualification de l'image native exacte et son installation restent à faire
avec l'utilisateur présent, en réutilisant les preuves encore recevables par
Device Lab. Les essais d'écran fixe ne constituent pas une preuve sur les gestes.

Une mise à jour du daemon hôte a changé l'environnement entre qualification et
installation. Les 46 contrôles de l'image permanente ont été rejoués avec succès
sur les mêmes octets, sources et entrées ; l'ancien reçu est conservé dans
`checks.before-daemon-upgrade.json`. Aucun essai matériel n'a été répété pour ce
changement. Les preuves et journaux sont dans le dossier de version `19` et
`artifacts/device-lab/interactive-display-20261112/release19-*`.

Mise à jour du 13 novembre 2026 : l'image permanente `17` (`1e860b2a…2bb83`)
est écrite après validation des 19 exigences d'admission, volume chiffré
conservé. Le même exécutable a réussi l'essai prolongé de dix minutes avec
603 mesures de batterie, 435 présentations acceptées et 54 alimentations du
watchdog du chargeur, sans erreur graphique, de charge ou de métrologie.
L'utilisateur confirme la stabilité avant/après la veille et le retour autonome
au Recovery, détecté à 725,915 s. Le secours avant les services ramène ensuite
seul le Recovery en 65,057 s, également confirmé par l'utilisateur. Ces essais
automatiques ne couvrent pas les gestes. L'utilisateur confirme désormais le
démarrage, le tactile et une amélioration, mais des passages noirs persistent
à l'ouverture/fermeture du menu d'alimentation et aux changements d'icônes du
centre de contrôle. GPU17 est conservée comme retour compatible.

Le correctif `18` sépare menu public et fermeture de session, annulation des
accès et retrait des pixels. Un bit conservateur par ressource délivrée préserve
les effacements après usage réel ; un contrôle jamais délivré ne retire plus
l’affichage. Les notifications ne reconstruisent plus les pages/flous, et leur
expiration restaure aussi le chrome sur le chemin CPU. La comparaison QEMU
conservée dans `artifacts/device-lab/interactive-display-20261112/release18-comparison.json`
rejoue 22 étapes : sept retraits inutiles sous GPU17, zéro sous GPU18 ; le
verrouillage retire toujours les sorties privées. Les pixels CPU à expiration
sont comparés à une reconstruction complète dans les trois profils. Ces
résultats ne mesurent ni des FPS tablette ni la stabilité de toutes ses entrées.
La première image ARM64 `18` a terminé ses dix minutes : 603 mesures,
447 présentations acceptées, fermeture du stockage et retour Recovery détecté.
Elle n'est pas installée : un scénario supplémentaire de six contrôles rapides
reproduit une fermeture de session due aux époques des commandes prioritaires.

Le correctif suivant lie atomiquement les contrôles d'accès et les résultats
d'une commande prioritaire à son époque d'exécution. L'annulation d'un contrôle
administratif par un autre contrôle sans retrait de pixels rejette uniquement
son résultat périmé ; authentification, révocation, faute et saturation gardent
la fermeture conservatrice. Le binaire `18` conservé échoue au même scénario de
six clics, tandis que le correctif passe les 24 cas interactifs QEMU, dont cette
rafale et la fermeture attendue lors de saturation. Le verrouillage pendant une
authentification Gen-Cypher passe également. Ces preuves sont dans les rapports
`artifacts/graphics-visibility-release18-race-{before-bounded,bounded}.json`.
Cette correction est intégrée à GPU19, qualifiée puis écrite comme indiqué ci-dessus.

Le diagnostic public `14b` réussit les
**48 comparaisons de pixels**, y compris les textes conservés et les positions
de geste qui échouaient. Le partage mémoire interne du GPU puis la sélection
du sampler pour les copies 1:1 corrigent les défauts reproduits, avec la même
tolérance RGB de 1. L'image permanente précédente `16` (`5e296f65…75eaa`)
avait réussi l'essai prolongé, le secours autonome et les 19 exigences
d'admission. L'utilisateur avait confirmé le démarrage, le tactile et une forte
amélioration, mais neuf passages au noir restaient visibles pendant les
transitions dans sa vidéo de 27,82 s. Le relevé numérique, sans copies des
pixels privés, est conservé dans
`updates/release-qualification-20261113-16/interactive-observation.json` sous le
dossier d'état du périphérique.

Le candidat `17` (`1e860b2a…2bb83`) corrige cette frontière dans le cœur commun.
Le curseur d'audit ne pilote plus la destruction des surfaces : une révision
distincte couvre verrouillage, révocation, expiration et faute. Les changements
ordinaires conservent l'image acceptée pendant la préparation asynchrone de la
suivante. La restauration authentifiée prépare également le registre et les
droits sous verrou avant publication, sans ouvrir les applications restaurées.
Le coût supplémentaire du moniteur est de 16 octets ; aucune nouvelle surface
ni file de frames n'est ajoutée. Voir le contrat dans
[native-graphics.md](../../docs/native-graphics.md).

Le parcours QEMU GICv3/VirGL de `scripts/smoke_graphics_visibility.py` reproduit
les ouvertures/retours Messages et Caméra, Notes, les mises à jour privées,
le verrouillage et les déverrouillages réels. La référence compilée effectue
10 retraits globaux inutiles ; le candidat en effectue **zéro** sur les mêmes
13 opérations ordinaires. Le quatorzième cas, restrictif, retire toujours les
surfaces privées et vide les tâches récentes avant la couverture publique.
Les rapports `artifacts/graphics-visibility-{baseline,final}.json` distinguent
explicitement cette preuve sur PC d'une mesure sur le panneau physique.
Les tests cœur, applications/politique/runtime, rustfmt, Clippy et les 46
contrôles de chacune des quatre variantes ARM64 passent. Les captures matérielles
et les reçus d'admission résident dans le dossier d'état
`updates/release-qualification-20261113-17/` ; les journaux d'exécution sont dans
`artifacts/device-lab/interactive-display-20261112/release17-*.log`.

État au 12 novembre 2026 : l'interface OGEN s'exécute avec le GPU natif dans le
système complet. L'essai court `release-qualification-20261112-09` a validé
46 présentations, veille/réveil, fermeture durable du volume, retrait graphique
et retour autonome au Recovery. Le même exécutable a ensuite réussi dix minutes
avec 432 présentations et 602 mesures de batterie ; l'utilisateur a confirmé un
affichage stable avant et après la veille ainsi que le retour autonome. L'erreur
de métrologie qui bloquait la restitution de l'alimentation GPU est corrigée.
Le secours avant ouverture des services a ensuite ramené seul le Recovery en
65,303 s. L'admission permanente est passée et l'image GPU `09` a été installée.
L'utilisateur confirme le démarrage et le tactile, mais signale des clignotements
et des textes/images brisés pendant les gestes. **L'affichage interactif reste
défectueux ; cette version n'est pas déclarée stable.** L'observation négative
est conservée dans `interactive-observation.json` du dossier d'image.

La capture brute et son rapport sont conservés sous
`state/devices/mt6763-tablet/updates/release-qualification-20261112-09/`, tentative
`d4fc0b8929028284548858a8fa267ea8`.
La tentative prolongée porte l'identifiant `e55ca02d5954f9d6c5cff4ae813a698a`.
Les diagnostics ci-dessous documentent les
étapes historiques et leurs images propres ; il n'est pas nécessaire de les
rejouer à chaque correction du système. Les soumissions acceptées ne sont pas
une mesure de FPS physiques, ni une preuve d'absence de clignotement du panneau.

### Correction des mises à jour interactives en cours de validation

L'essai `10`, tentative `9db89047e77f99d6ba6726803acf27d2`, conserve
378 présentations et une reprise de veille visuellement stable ; sa publication
après EOF mesure au plus 15 968 µs, sans mesure de FPS physiques. Il échoue à la
qualification : une conversion thermistance expire au démarrage, puis empêche
la restitution électrique. Le tactile est filtré par l'épisode automatique ;
les gestes restent à valider en mode permanent. Aucun succès de recharge ou de
stabilité interactive n'est déduit de ces présentations. Le retour GPU `09` a
été réécrit ; les preuves négatives et la capture brute `10` restent conservées.

Le correctif suivant permet au BSP de différer les gros effacements CPU
pendant un échange de métrologie, tout en avançant jobs/fences/arrêt du lecteur.
Les mêmes octets restent possédés et doivent tous être effacés avant réutilisation.
Le travail différé ne crée pas de réveil graphique continu : l'échange dispose
déjà de sa propre échéance. La trace d'échec `484` conserve l'écart maximal entre
deux polls et le temps depuis l'acquisition ; elle permettra de distinguer la
famine logicielle d'une conversion matérielle qui ne termine pas.

L'essai `11`, tentative `d1b2e5dff757e7857972176062965576`, échoue aussi :
375 publications, horloge et réveil observés stables, mais aucune mesure complète
ni alimentation du watchdog du chargeur. L'écart maximal entre polls est de
8 714 µs ; l'ADC batterie expire pendant son déclenchement. Différer les seuls
effacements ne suffit donc pas. Le modèle ADC reproduit ce même échec avec une
lecture tactile de 8 ms répétée entre chaque étape commande/réponse/acquittement :
les échanges WACS peuvent rester sous 20 ms alors que leur ensemble dépasse
les 50 ms de conversion. Le BSP diffère désormais l'acquisition tactile synchrone
pendant ce court échange, sans bloquer les entrées déjà reçues ni les fences GPU.
Les trois conversions passent au rythme de maintenance existant de 50 µs dans
ce modèle. La correction attend sa preuve sur la tablette ; aucun délai ou
seuil électrique n'est élargi.

Le service expose aussi sa cause fatale pendant la désactivation/restauration,
sans attendre l'état final. Une erreur de métrologie garde sa cause `Transport`
alors que l'I²C indépendant ferme le chargeur : tester seulement l'état `Failed`
retardait à tort la fin de l'épisode. Les pauses thermiques et retraits du câble
restent réversibles ; ils ne sont pas des erreurs fatales. Les tests couvrent
la détection pendant le drain, sa conservation après fermeture et la reprise
après pause thermique.

Le candidat `13` signale bien cet échec dès le démarrage (0,467 s), puis ferme
le stockage et exporte son résultat négatif. Différer le tactile ne suffit pas :
la conversion expire encore pendant son déclenchement, avec un écart maximal
de 8,789 ms. La trace montre simultanément les jalons du bootstrap de stockage.
Un chemin concret long est identifié dans le journal lui-même : chaque jalon
réencodait et recopiait tout l'historique dans la RAM réservée, IRQ masquées.
La correction suivante ne republie que la ligne modifiée et les huit octets
d'en-tête, signature invalidée avant la copie et publiée en dernier. Le travail
d'écriture est borné à **94 octets par commit**, au lieu de 14 992 au plein
historique. Les tests comparent chaque mise à jour à l'encodage intégral,
y compris remplacement, saturation et nouvelle session ; capacité, ordre et
format du rapport restent identiques. Aucun délai du chargeur n'est relevé.
Le rapport conserve désormais le nombre d'octets écrits et la plus longue durée
de commit IRQ masquées (`485`/`486`, ticks à 13 MHz). Cette réduction du travail
est prouvée sur modèle.

L'essai prolongé `15`, tentative `2e31567e91e88e38c016a44b320015ae`, reçoit
un rapport cohérent : **603 mesures de batterie, 448 présentations, aucune
erreur de métrologie**, veille/réveil, fermeture du stockage et restitution
électrique réussis. Les 246 644 commits ont écrit 23 184 536 octets ; le plus
long dure 315,462 µs sous IRQ masquées. Cette mesure n'est ni un temps de rendu
ni un gain de FPS ; l'ancien candidat échouait avant une charge comparable.
L'utilisateur observe un affichage stable avant et après la veille. Le retour
Recovery est détecté côté USB à 725,489 s et confirmé autonome par l'utilisateur.
Le secours au démarrage du même exécutable, tentative
`75bd49ac645a44e042189dd7c0d67295`, ramène ensuite le Recovery en 65,228 s,
également confirmé sans intervention. Après relecture de la dernière restauration
et admission permanente, l'image `15` (`0c210b2b…af2c4d2`) est écrite sur la
tablette, volume OGEN conservé. La vidéo utilisateur de 34,43 s confirme le
démarrage et le tactile, mais **la validation graphique interactive échoue** :
des textes et icônes disparaissent pendant les transitions de pages et
d'applications, puis reviennent au repos. L'observation négative et les repères
temporels sont conservés dans `interactive-observation.json` du dossier `15`.
La vidéo privée n'est pas copiée dans les artefacts. Le tactile étant filtré
pendant l'épisode automatique, le succès prolongé ne couvrait pas ces gestes.
Le défaut interactif n'est pas corrigé ; les futurs contrôles graphiques doivent
comparer le contenu des vues en mouvement, pas seulement leurs soumissions.

Le chemin continu changeait les adresses dès la complétion GPU, au milieu d'une
trame possible. Le candidat attend un EOF fraîchement armé avant cette écriture,
puis conserve **deux autres EOF** avant de libérer l'ancien lecteur. Un événement
antérieur, dupliqué ou sans fin de trame ne publie rien. L'attente et la publication
partagent le délai existant de 100 ms ; une frontière tardive ne le renouvelle
pas. Révocation, effacement et récupération gardent leur arrêt/inactivité.
Le coût est une attente de trame supplémentaire, sans nouveau tampon, allocation,
registre, baisse de définition ou de qualité. Cet EOF ne donne pas un horodatage
de dalle ni une garantie de vblank : son effet visuel reste à vérifier sur matériel.

L'adaptateur du noyau continue aussi les fences et les événements du présentateur
pendant un échange court du chargeur. Il diffère seulement la préparation de scène
et les téléversements initiaux. Le nouveau test QEMU utilise le vrai renderer
VirGL : l'ancienne interface échoue car aucun progrès GPU n'a lieu pendant ces
échanges ; le candidat passe avec le cycle stockage/veille/réveil/charge.
Le présentateur natif est testé sur 1 000 changements, pertes d'écriture/IRQ,
expiration et révocation. Les scènes du schéma, de son annulation et de saisie
sont encodées en 54 instantanés supplémentaires dans les trois profils.
Ces contrôles ne constituent pas une validation des pixels Mali sur la tablette.

Les preuves avant/après résident dans
`artifacts/device-lab/interactive-display-20261112/`. La trace `4d5=(1,2)` distingue
attente avant publication et retrait après publication ; le temps `4d3/4d4`
inclut désormais cette attente. Il ne mesure toujours ni noir de dalle ni FPS.

## Identité mesurée et annonces contradictoires

- L'ancienne annonce GLES indique Mali-G71 ; ce n'est pas une preuve matérielle.
- Le DTB sauvegardé décrit `/mali@13040000`, `arm,malit860`, `arm,mali-midgard`.
- Le GPU_ID lu nativement vaut **`60a00002`**, session `109ba761`.
  Le modèle `6000` correspond à G71/Bifrost après application du masque de modèle
  `f00f` sur le mot produit. Le produit brut `60a0` et la révision `0002` sont
  conservés dans la cible de compatibilité : ils ne sont pas interchangeables
  avec `60000002` ni avec une autre révision.

Référence du format : [comparaison de modèle Panfrost](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_device.h)
et [table des modèles](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_gpu.c).
Ces sources documentent les champs ; aucun pilote Linux n'est embarqué dans OGEN.

Source : DTB SHA-256
`af4edd0a7c70d964deb74035a4cbcefb1ca4d2603b68af5436d8feddedb81d1a`.
Les captures brutes restent dans le dossier privé de restauration, hors du code.

## Accès aux registres

`gpu_check.py` vérifie le noyau d'origine exact, ses symboles et les callbacks
d'accès. SHA-256 du noyau décompressé :
`1e4c55ddb11dbf6f4956a5bc0165e26660d9becd1d22260837d13c573c4b4de7`.
L'accès aux registres appelle `pm_callback_power_on` : tension GPU, cinq étapes
de préparation/activation d'horloge, délais et sélection de fréquence. L'audit
est statique ; il ne prétend ni exécuter ni valider électriquement cette séquence.

Le DTB annonce la fenêtre GPU `0x13040000 + 0x4000`, les IRQ JOB/MMU/GPU et les
dépendances MFG, MTCMOS, VGPU et VSRAM_GPU. Aucune adresse issue du DTB n'est
automatiquement mappée ou exécutée. Même une lecture peut bloquer un bus dont le
domaine est éteint : pas de sonde GPU brute avant qualification de l'alimentation.

## Premier relevé après installation

`port/src/gpu.rs` et `core-preview/runtime/gpu.rs` relèvent une fois au démarrage
13 registres toujours alimentés : état des quatre domaines MFG dans les deux
registres SPM, contrôles de domaines, protections INFRA, multiplexeur et PLL.
Dix mots PMIC sont lus par le transport borné existant. VSRAM_GPU, VPROC et VCORE
restent des observations distinctes : leur nom ne donne pas la propriété d'une
alimentation. Le callback original change notamment le mode de VPROC ; le
reproduire sans qualifier son partage serait incorrect.

L'audit exact extrait les champs des getters PMIC et les descripteurs
horloge/PLL. Il identifie le gate MFG au **bit 10**, et le multiplexeur TOP à
`0x50`, bits 24–25 avec gate au bit 31. Cette extraction ne valide pas une
séquence électrique. Le diagnostic ne mappe même pas les fenêtres GPU/MFG,
ne change ni tension, fréquence, reset ni domaine, et ne lance aucun DMA.

Le mode est explicite, lié au binaire et interdit dans les images permanentes.
Il exige un profil tactile mesuré, l'armement RTC du retour Fastboot, une durée
de 45 secondes et l'absence de périphérique bloc. Son écran réutilise le tampon
du laboratoire (4 096 000 octets maximum, alloué une seule fois) ; les valeurs
sont retenues, sans relecture MMIO ni allocation par frame. Une session et un
code public permettent de rattacher une observation visuelle au bon essai.
Une observation saisie manuellement ne constitue ni attestation, ni GPU_ID,
ni qualification du rendu accéléré.

Le premier relevé natif, session `7d3841a5`, donne deux états SPM identiques
`3240634c` : les quatre domaines GPU sont éteints. VSRAM_GPU est désactivée,
VPROC et VCORE sont activées. Le multiplexeur vaut `01000600`, la PLL
`00000181 / 0213b13b / 80000001`. Les valeurs programmées sont relevées ; ce
ne sont pas des mesures analogiques de tension. La photo, sa transcription
complète et ses empreintes restent dans le dossier privé de cette session.
Le retour Fastboot a été détecté, l'image OGEN précédente restaurée, puis son
bon fonctionnement confirmé par l'utilisateur.

Le chemin `owned-probe` conserve le **dernier OGEN observé**, son empreinte et
son journal avant de toucher BOOT. Un arrêt du processus ou une coupure USB
laisse une restauration reprenable, même si le code du diagnostic a ensuite
changé. `userdata`, recovery, GPT et firmware ne sont pas écrits. Voir les
commandes dans [DEVICE_LAB.md](DEVICE_LAB.md#diagnostics-après-installation).

## Test d'identité avec activation temporaire

`gpu-identity` ajoute un contrat explicite à `owned-probe`. Son image possède
un marqueur distinct, seize contrôles hors ligne et aucun périphérique bloc.
Le protocole Rust de `port/src/gpu/power.rs` est comparé aux écritures des
routines MTCMOS d'origine exécutées sur des registres synthétiques ;
`gpu_power_check.py` vérifie aussi le setter PMIC et les huit lectures de
propriétés GPU. Ce modèle ne valide pas électriquement le matériel.

Avant toute activation, le code exige le point d'horloge hérité observé,
l'arrêt des quatre domaines et les sélecteurs de tension attendus. La seule
écriture PMIC possible est le bit d'activation VSRAM_GPU. PLL, multiplexeur,
VPROC, VCORE, tensions et DVFS ne sont jamais programmés. Une preuve typée de
rail prêt précède l'activation des domaines et du gate ; les seuls accès GPU
sont huit lectures de propriétés, avec une seconde lecture de GPU_ID.
Les pages de commandes de jobs et de MMU GPU ne sont pas mappées.

Chaque attente est bornée, y compris si le timer se fige. Les 29 points
d'interruption des écritures d'activation sont testés. L'arrêt est ordonné :
mise au repos MFG, gate, protections de bus, domaines en sens inverse ; une preuve typée d'arrêt
est nécessaire avant de désactiver le rail. Une restitution incertaine conserve
le rail et utilise le reset Fastboot déjà armé. Les protections GPU sont laissées
fermées jusqu'au reset ; cela ne prétend pas restaurer bit pour bit tous les
états incohérents hérités du chargeur. Aucune tâche GPU n'est soumise.

Le diagnostic ajoute deux tables de pages, soit 8 Kio, uniquement à ce mode ;
la capacité réelle est contrôlée dès l'entrée du noyau, avant l'essai matériel.
Les images permanentes refusent ce mode et gardent leurs mappings habituels.

Le premier essai d'identité a relevé `L2=07120206`, `SHADER=00000000`,
`TILER=00000809`, `MEMORY=00000001`, `MMU=00002830`, `AS=000000ff`, `JS=00000007`.
`SHADER` est un champ de capacités, **pas** le masque de cœurs présents.
Le bilan v1 `00000000` indique une lecture réussie mais ni arrêt confirmé ni
restitution du rail ; le reset Fastboot a permis de restaurer l'image OGEN.
La photo et sa transcription complète sont conservées dans
`state/devices/mt6763-tablet/gpu/identity-20261109-02/`.

L'analyse a isolé une erreur dans le prédicat d'inactivité AXI : les deux bits
14–15 doivent être nuls, ou l'acquittement bit 24 présent. L'ancien test ne
couvrait que le second cas. L'oracle exécute maintenant les six cas d'état dans
la routine d'origine, avec borne d'instructions, et les tests Rust couvrent les
délais, timer figé et réessai après bus occupé. Aucun résultat synthétique n'est
présenté comme validation matérielle de cette correction.

Le bilan v2 expose séparément les erreurs d'activation, d'arrêt et de restitution,
puis les deux bits de succès ; le succès complet vaut `00000003`. En cas d'échec
d'arrêt, le registre et sa dernière valeur sont affichés et tracés. Aucun polling
supplémentaire n'est introduit dans le rendu.

La tentative `c9fe59e2` de la session `8ab01287` a affiché `00030000` :
expiration sur le registre d'horloge `13000000`, relu à zéro. Elle n'a donc pas
atteint le contrôle AXI corrigé. L'image OGEN a été restaurée et son retour
confirmé. Le callback d'origine effectue trois préparations MFG avant cette
coupure : `+b0` bit 0 effacé, `+10` bit 17 positionné, `+180` octet bas à 3,
puis attente du bit 2 de `+188`. Cette préparation manquait au premier portage.

`gpu_clock_check.py` exécute le constructeur de l'horloge, les opérations du
descripteur réellement enregistré et le callback d'arrêt d'origine en émulation.
Il vérifie le masque `400`, les offsets d'état/activation/coupure, les trois
écritures de préparation et l'absence de coupure lorsque le bloc reste occupé.
Le pilote Rust reproduit cette séquence avec délai et plafond d'itérations.
Une expiration conserve les domaines et leur alimentation jusqu'au reset de
retour ; aucune attente n'est supprimée pour déclarer artificiellement le succès.
La session `4ead9b15`, tentative `9a017298`, confirme cette correction sur la
tablette : GPU_ID `60a00002`, bilan v2 **`00000003`**, arrêt GPU et alimentation
restaurée. La photo et sa transcription sont conservées sous
`state/devices/mt6763-tablet/gpu/identity-20261109-05/attempts/`.
Le retour Fastboot a été détecté et BOOT remis à l'image OGEN connue ; la tablette
reste en Fastboot selon le parcours demandé, sans prétendre à une nouvelle
observation de son UI. Ce relevé visuel n'est pas une attestation matérielle.

Le callback horloge exact envoie une commande ordonnée, sans attendre une
relecture du bit de gate après coupure de l'horloge. Le portage avait ajouté
cet acquittement non établi, qui a expiré sur la tablette. L'arrêt suit désormais
le protocole du callback ; la preuve autorisant la coupure d'alimentation reste
la mise au repos MFG, les protections de bus, les acquittements SRAM et **les deux
banques SPM** confirmant les quatre domaines éteints. Une commande de gate seule
ne produit jamais cette preuve. Le test exerce un état de gate restant à zéro,
avec et sans acquittements des domaines ; le second cas refuse toujours de couper
l'alimentation. Les délais des acquittements matériels restent inchangés.

## Reset et inventaire complet sans DMA

Le type **`gpu-reset`** ajoute un contrat explicite au diagnostic d'identité.
`port/src/gpu/control.rs` n'est accessible qu'après acquisition du domaine et
double lecture du GPU_ID exact `60a00002`. Une tentative consomme ce droit,
même en cas d'échec ; l'arrêt du domaine le révoque. Les seules commandes
autorisées sont masque d'interruption GPU à zéro, acquittement du bit de reset,
et soft-reset. Aucun hard-reset, shader, job, adresse mémoire, MMU ou réglage de
fréquence n'est accessible par ce transport.

Le relevé regroupe les 41 mots du getter d'origine : capacités générales,
threads/TLS, textures, 16 slots, masques shader/tiler/L2/stack. Deux soft-resets
doivent chacun produire un **nouvel** acquittement, effaçable ensuite. Les 41
valeurs doivent rester identiques après chaque passage. Le délai est au plus
500 ms et 100 000 lectures par attente, y compris avec compteur figé. Le compteur
de resets et la phase d'échec sont conservés ; une erreur ne déclenche aucun
réessai caché. Les propriétés et résultats sont des snapshots de démarrage,
sans allocation ni relecture dans le rendu. La trace regroupe deux propriétés
par enregistrement et conserve sa capacité de 128 événements ; aucun tampon
d'écran supplémentaire ni mapping MMIO supplémentaire n'est ajouté.

L'oracle `gpu_control_check.py` exécute le getter complet et les chemins de
reset, timeout et acquittement du noyau sauvegardé exact, avec services simulés.
Il devient le dix-septième contrôle obligatoire de cette image. La variante
native emploie un polling masqué : observer le bit de reset **ne valide pas la
livraison d'une interruption au CPU**. Le protocole masqué est également décrit
dans [Panfrost](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_gpu.c).
Ce diagnostic reste absent des images permanentes. La session `babe1367`,
tentative `22235bb6`, a confirmé les deux bilans `00000003` sur la tablette.
La photo complète et les 41 valeurs sont conservées sous
`state/devices/mt6763-tablet/gpu/reset-20261109-01/attempts/` ; le préfixe de
session est coupé sur la photo et la liaison repose sur la tentative hôte active.
Le masque shader vaut `3`, tiler et L2 valent `1`, les mots hauts sont nuls.
Threads/workgroup/barrière valent `180`, TLS brut vaut zéro : cette valeur brute
n'autorise pas une allocation TLS nulle. BOOT a été restauré et Fastboot conservé.

## Livraison de l'interruption GPU

`gpu-irqs` regroupe les tests précédents et deux resets utilisant cette fois
le véritable chemin IRQ du noyau, après son initialisation et avant le premier
rendu. `Display::enable_interrupts` déclenche ce diagnostic une seule fois ;
les images ordinaires n'exécutent aucun de ces contrôles. Aucun polling, trace
ou allocation ne se produit dans le handler IRQ : il masque la source, acquitte
le bit de reset et publie un compteur atomique, puis le GIC effectue son EOI.

Le DTB exact lie GPU/JOB/MMU aux INTID 290/292/291. Seul **290** est pris en
charge ici. Le bail de `port/src/interrupts/spi.rs` refuse une route déjà active ou
activée, conserve priorité/configuration/routage, puis restaure
ces champs après masquage de la source. Il n'écrit ni groupe de sécurité, ni
contrôle global du distributeur, ni effacement forcé d'un IRQ actif. Avec DS=0,
le registre de groupe est RAZ/WI depuis EL1 non sécurisé ; un zéro ne devient
donc pas une décision de propriété. Les relectures de priorité, route et enable
refusent les accès ignorés. [Contrat ARM IGROUPR](https://support.arm.com/documentation/ddi0595/2021-06/External-Registers/GICD-IGROUPR-n---Interrupt-Group-Registers).

Le dix-huitième contrôle obligatoire exécute ce même bail Rust et 100 IRQ dans
QEMU, depuis EL1 puis EL2. Le modèle QEMU n'implémente pas INTID 290 : il emploie
INTID 200 ; les tests hôte exercent également les offsets et masques de 290.
Cette vérification utilise un GIC à un seul monde de sécurité et une injection
logicielle, pas un GPU émulé. Elle ne prouve pas la livraison sur la tablette.

La session `4081b896`, tentative `f2904489`, a affiché Reset/Arrêt `00000003`
et IRQ `03000003` : le bail a refusé une interruption héritée en attente,
avant toute activation SPI. ENABLE/ACTIVE étaient nuls ; PENDING valait
`0100f7ff`. La photo et la restauration OGEN avec maintien Fastboot sont
conservées dans `state/devices/mt6763-tablet/gpu/irqs-20261109-02/attempts/`.

Le DTB décrit des IRQ GPU **level-low** et deux banques de polarité MediaTek.
`mediatek,reg_len_pol0=8` place INTID 290 dans la seconde banque, à **`0c530690`,
bit 2** ; appliquer une formule à une seule banque aurait visé un autre registre.
`gpu_polarity_check.py` exécute le préfixe d'initialisation et `gic_set_type` du
noyau exact sur mémoire synthétique, avec les limites de banques et quatre
types de déclenchement (84 cas). C'est le dix-neuvième contrôle obligatoire ;
il ne valide pas électriquement la correction. Aucun pilote d'origine n'est
embarqué dans l'image Rust.

La variante IRQ mappe une seule page MCUCFG supplémentaire et réserve une
table de pages supplémentaire (4 Kio), vérifiée par le plan mémoire à l'entrée.
Le propriétaire doit masquer/acquitter la source GPU, configurer et relire son
seul bit de polarité avant de pouvoir effacer l'état pending hérité. Un bit
encore actif ou réasserté interdit l'activation ; aucun IRQ actif n'est effacé.
Le chemin SPI strict continue de refuser pending pour les autres appelants.
La polarité d'origine n'est restaurée qu'après désactivation et restitution de
la route. Son état initial peut alors réaffirmer pending, sur une ligne qui
reste désactivée ; le diagnostic ne le réinjecte pas et ne le masque pas dans
ses preuves. La trace v2 exige la preuve de configuration et restauration de
polarité en plus des deux événements reçus. L'écran expose ces trois valeurs.

Le succès matériel attendu est `Reset=00000003`, `IRQ=00000203`,
`Arrêt=00000003`. Les deux IRQ doivent chacune correspondre à un nouveau reset,
sans faute, puis source et route doivent être arrêtées. Un arrêt incertain
interdit la coupure du domaine et utilise le retour Fastboot déjà armé. Les IRQ
de jobs et de MMU restent à qualifier avec leurs futurs protocoles ; ce test
ne fait toujours aucun DMA ni rendu.

La session **`ab3dcb3c`**, tentative **`162a7013`**, confirme la correction sur
la tablette : **Reset `00000003`, IRQ `00000203`, Arrêt `00000003`**, deux IRQ
reçues avec statut GPU `00000100`. La polarité est passée de `0` à `4`, puis a
été restaurée. La photo est conservée dans
`state/devices/mt6763-tablet/gpu/irqs-20261109-03/attempts/` ; son pied de page
est coupé, donc la liaison de session repose sur la tentative hôte active et la
réponse utilisateur, pas sur une attestation. Fastboot est revenu, BOOT OGEN a
été restauré et la tablette reste en Fastboot. Cette preuve qualifie seulement
la ligne GPU de contrôle, jamais les IRQ de jobs/MMU ni l'accélération.

```sh
python3 tools/device-lab/main.py graphics --device mt6763-tablet \
  --dtb state/devices/mt6763-tablet/recovery/20261106T193211.502866Z/runtime.dtb \
  --snapshot state/devices/mt6763-tablet/recovery/20261106T193211.502866Z \
  --renderer-claim Mali-G71
```

## Conditions avant activation

1. Porter et tester tension, horloges et reset, avec échéances bornées et retour
   vers le dernier OGEN fonctionnel ; lire ensuite GPU_ID et les capacités.
2. Réserver une arène privée, établir MMU GPU et visibilité cache, vérifier les
   interruptions et l'arrêt DMA. Aucune mémoire applicative, coffre ou firmware
   ne doit être accessible par ce GPU.
3. Produire les shaders du produit et de sa révision confirmés avec un compilateur
   hors ligne épinglé, puis vérifier motifs hors écran et lecture de retour.
4. Qualifier séparément le contrôleur de dalle/M4U/SMI, les surfaces partagées et
   le retrait synchronisé du scanout ; l'affichage CPU hérité ne prouve pas cela.
5. Exercer timeout, verrouillage en vol, veille/réveil et comparaison thermique
   à résolution/profil identiques avant tout changement du chemin par défaut.

### Diagnostic mémoire privée, avant le premier travail hors écran

`gpu-memory` est implémenté et son premier essai est observé sur cette unité. Il compose
les contrôles alimentation/reset/IRQ précédents et un automate Rust indépendant
des transports (`port/src/gpu/memory.rs`). L'image de production ne l'active pas.
Il ne soumet aucun job et ne construit aucune entrée feuille valide.

Le vingtième contrôle obligatoire (`gpu_memory_check.py`) exécute la sélection
de fonctionnalités du GPU brut `60a00002` dans le noyau sauvegardé : le bit 26
est absent et le constructeur retenu est **Mali legacy 4K**, pas AArch64. Les
paramètres exacts sont `TRANSTAB = racine | 7`, `MEMATTR = 008d884d4f48`,
`TRANSCFG = 0` ; un descripteur invalide vaut **2**. L'oracle distingue également
le constructeur AArch64, exerce les attentes et la révocation `TRANSTAB = 0`,
ainsi que les commandes L2. Le préfixe de nettoyage de cache est exécuté jusqu'à
la fin du polling, avant l'appel secure-world d'origine, qui n'est pas reproduit
dans OGEN. Les registres restent synthétiques dans ces contrôles hors ligne.

Le BSP réserve **16 Kio à `48000000`**, exclusivement dans la réservation noyau
transmise par LK et après exclusion des réservations firmware, du DTB, de l'image,
du heap, de la trace et du scanout. Le second bloc de 4 Kio (`48001000`) contient
512 entrées invalides ; les trois autres portent des sentinelles. Le mapping CPU
est Normal Non-cacheable, EL1 uniquement et non exécutable. La variante ajoute
deux pages MMIO JOB/MMU et une table CPU de 4 Kio aux besoins de `gpu-irqs` ;
la page JOB est seulement lue par le transport typé. Aucune adresse physique
libre n'est acceptée depuis un appelant applicatif.

Après vérification de tous les AS, slots et cœurs inactifs, le diagnostic active
seulement L2, publie/révoque AS0 deux fois, exige un nouveau nettoyage de cache
achevé, puis éteint L2 et vérifie les sentinelles. Les attentes ont une borne
temporelle et une borne d'itérations, même si le compteur se fige. Une révocation
incertaine interdit la coupure du domaine ; la réserve reste détenue jusqu'au
retour Fastboot armé. Les tests injectent des écritures échouées avant/après leur
application, une MMU occupée, des fautes, un compteur figé/enroulé, des gardes
modifiées et des complétions anciennes ou absentes.

Le succès attendu est **Mémoire `00000207`, IRQ `00000203`, Arrêt `00000003`**.
La trace versionnée conserve code, phase, réserve, cohérence et dernier registre.
Son décodage exige aussi les preuves de restitution IRQ/alimentation et la session
correspondante. Il ne valide que le cycle d'un espace vide : les indicateurs de
traduction réelle, visibilité CPU/GPU, IRQ MMU, DMA et accélération restent faux.
La commande et le parcours de restauration sont dans [DEVICE_LAB.md](DEVICE_LAB.md).

La session **`5a85bc40`**, tentative **`bf8db0c7`**, a affiché Mémoire `00000207`,
IRQ `00000203`, Arrêt `00000003`. La photo montre deux cycles AS0, espace révoqué,
L2 éteint et gardes intactes, phase/arrêt `00000705`, racine `48001000` et réserve
`4000` octets. Les registres de cohérence et TTBR/CFG initiaux sont nuls ; ces
valeurs ne prouvent pas une cohérence CPU/GPU. Le préfixe de session est visible
sur la photo archivée sous `state/devices/mt6763-tablet/gpu/memory-20261109-01/attempts/`.
La preuve est visuelle, sans téléchargement de trace ni attestation matérielle.
Fastboot USB est revenu et BOOT OGEN a été restauré avec maintien en Fastboot.

### Étapes restantes vers un premier travail hors écran

Le diagnostic **`gpu-dma`** a réussi sur cette unité le 9 novembre 2026,
avec observation visuelle archivée, distincte du succès d'AS0 vide.
Le format des descripteurs de job est disponible
dans `src/panfrost/lib/genxml/v6.xml` de l'archive Mesa épinglée du compilateur :
header de 32 octets aligné à 64, job `Null=1`, `Write value=2`, payload à +32 et
écriture immédiate 64 bits de type 7. Ce format est confronté aux descripteurs
Rust par une référence indépendante extraite de l'archive vérifiée. Les constructeurs legacy de feuilles
(`696cb8`) et de liens de tables (`696d5c`), la préparation de soumission
(`6a4764`), les opérations MMU (`6a9804`) et l'arrêt de job (`6a51e4`) du noyau
exact ont été inspectés. `gpu_dma_check.py` exécute les constructeurs de feuilles,
la sélection exacte des fonctionnalités/errata, la préparation des trois jobs,
la commande START, les masques d'alimentation shader et le drainage MMU sur
registres synthétiques. Les services d'ordonnancement d'origine ne sont pas
exécutés ni chargés dans l'OS. L'arrêt de job incertain n'est pas encore porté :
le test conserve alors ses pages et utilise le reset Fastboot global déjà armé.

`dma_image.rs` détient une réserve de **32 Kio à `48010000`**, indépendante des
16 Kio de l'essai vide. Le BSP exclut les revendications système/firmware et le
mapping CPU est NC/XN. La racine est `48011000`, suivie de trois tables ; les seules
feuilles sont VA `100000` → PA `48015000` (commandes) et VA `102000` → PA `48016000`
(résultats), lecture/écriture et NX, MEMATTR index 3. Les gardes et les tables ne
sont pas mappées comme données GPU. L'attribut GPU `88` est celui défini par
l'implémentation ; il n'est pas présenté comme un cache cohérent avec le CPU.

Les trois jobs sont entièrement construits par le noyau : Null, écriture A,
écriture B. Les deux valeurs sont dérivées du nonce public de session et les
résultats initialisés à leurs compléments. `dma.rs` exige une nouvelle complétion
par job, un slot inactif et un registre d'exception nul ; l'état DONE est vérifié
séparément dans chaque descripteur après retrait. Aucune IRQ JOB/MMU n'est activée. Les
flushes de début/fin sont complets, la réduction de flush est désactivée, le
drapeau de chaîne alterne comme dans le pilote exact. La réserve n'est jamais
libérée par Drop ; les écritures START sont considérées potentiellement actives
avant leur émission. Un doute interdit la révocation et la coupure d'alimentation.

Après fin des jobs, le diagnostic verrouille et vidange quatre pages à `100000`
avec FLUSH_MEM, nettoie les caches, éteint les shaders, révoque AS0 et éteint L2.
Le CPU ne lit les résultats qu'après cet arrêt ; tous les mots des tables,
commandes et gardes sont comparés à l'image attendue. La réussite attendue est
`DMA=0000030F`, `Mémoire=00000207`, `Arrêt=00000003`. Une lecture correcte ne
valide encore ni les fautes de permission, ni les IRQ JOB/MMU, ni les shaders.

Premier essai matériel `dma-20261109-01`, session `f5e9fc71` : mémoire `207`,
arrêt `3`, DMA `0600000e`, aucun job soumis. Le registre `13041858` restitue
`3b00` après écriture de `83b00` : seul le bit 19 du conseil de priorité 8
manque. Ce champ est distinct des bits AS, flush et écriture des descripteurs
dans le [protocole JM](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/panfrost/panfrost_regs.h).
Le portage conserve l'écriture d'origine et accepte ce seul bit relu à zéro,
uniquement sous l'admission du GPU exact `60a00002`. Tous les autres bits sont
comparés strictement avant START ; un test altère chacun d'eux et exige zéro
soumission. La photo et l'échec sont conservés dans le dossier de cet essai,
avec l'acquittement de restauration de BOOT OGEN et maintien en Fastboot.
Ce résultat ne qualifie pas encore les lectures/écritures GPU.

Deuxième essai `dma-20261109-02`, session `eff79627` : le job Null produit une
nouvelle complétion DONE, NEXT et STATE reviennent à zéro, sans faute MMU.
`JS_STATUS=0` est l'état sans exception, et non le mot DONE `1` du descripteur.
L'ancienne confusion entre ces deux espaces de codes déclenchait `06010000`,
retenait les pages et l'alimentation jusqu'au reset Fastboot prévu. Le protocole
de résultat DMA **v2** sépare désormais complétion, inactivité, absence de faute
et writeback mémoire ; le décodeur refuse les anciens résultats v1. Des tests
refusent un slot non nul et un descripteur resté inchangé malgré DONE. Aucun
résultat mémoire n'a été lu dans cet essai arrêté avant révocation.

Troisième essai `dma-20261109-03`, session `755d53d6` : **DMA `0000030f`,
Mémoire `00000207`, arrêt `00000003`**, trois jobs soumis et terminés. Les valeurs
`cb5ca40791030844` et `8260d162afad4165` correspondent exactement au nonce de
cette session ; comparaison complète, révocation et extinction sont confirmées.
La photo est conservée dans `state/devices/mt6763-tablet/gpu/dma-20261109-03/attempts/`.
Il s'agit d'une preuve visuelle, sans trace native téléchargée ni attestation.
BOOT OGEN a été rétabli et la tablette reste en Fastboot. Aucun shader, pixel,
traitement d'IRQ JOB/MMU ou faute de permission n'est encore qualifié.

### Premier dessin hors écran, résultat matériel conservé

`clear_image.rs` définit désormais deux surfaces RGBA8 linéaires de **17×17**
et **13×19** pixels, strides 128 et 64, dans la page résultat déjà réservée,
aux offsets `100` et `9c0` (hexadécimaux). Les couleurs
complémentaires proviennent du nonce de session. Deux descripteurs framebuffer
v6 de 192 octets et une table d'échantillon unique résident dans la page de
commandes. Ni shader, tiler, CRC, depth/stencil, mémoire applicative ni scanout
ne sont adressés. `gpu_clear_check.py` construit indépendamment ces descripteurs
depuis le XML v6 vérifié ; le test Rust compare la page de commandes complète.
Les champs et séquences proviennent aussi de `pan_desc.c`, `pan_jm.c` et
`pan_samples.c` du même commit Mesa épinglé ; ils ne sont pas chargés dans OGEN.

`dma::run_with_clear` exécute d'abord le test DMA inchangé, puis exige son bilan
complet `30f` avant de réinitialiser la réserve exclusive. Le second lot contient
un Null et deux jobs Fragment ; le drapeau de chaîne continue à alterner entre
les lots. Le protocole de fin, caches, révocation et comparaison est partagé,
avec résultats distincts `280..288` (DMA v2) et `290..299` (pixels v2). Les 536
pixels, le padding de chaque ligne et tous les mots hors surface sont vérifiés
après le second retrait. Le dernier enregistrement contient deux mots, un par
surface : largeur, hauteur, stride et offset, chacun sur 16 bits, du poids fort
au poids faible. Ce format conserve les résultats dans la réserve de 128 traces,
y compris le statut et le retour final. Un ancien bilan pixels v1 reste lisible, mais ne
prouve jamais les nouveaux cas de rasterisation.
La réserve reste de 32 Kio ; aucun framebuffer supplémentaire n'est alloué.

Les tests couvrent le refus du second lot après échec DMA, les fautes MMU,
l'altération du dernier pixel, du demi-mot de garde à côté d'une fin de ligne
impaire, l'omission de la dernière tuile, les espaces de garde, et une interruption avant
et après chaque écriture des deux lots. Le journal de 128 entrées conserve le
dernier échantillon batterie/RTC/affichage pour empêcher ces relevés récurrents
d'évincer les preuves GPU. Ce test ne présente aucun de ces pixels sur la dalle.

La session `fe0a6af91bc6fc4a805dbcc6e931702f`, tentative
`4dea43bea3f40e9ee1f1778624aa85b4`, a confirmé les deux bilans **`0000030f`**
sur la tablette : trois tâches DMA puis trois tâches dont deux surfaces, les
**536 pixels**, tous les paddings et gardes, le retrait mémoire et l'arrêt du
GPU. Le rapport public a été récupéré automatiquement par l'USB natif, câble
conservé, et reste sous `state/devices/mt6763-tablet/gpu/clear-raster-v2-20261109-02/`.
Ce succès ne qualifie ni shader, ni interruption JOB/MMU, ni faute de permission,
ni présentation de l'interface. Le retour USB Fastboot a pris environ 65 s avec
deux apparitions intermédiaires du preloader ; sa cause reste indéterminée.
L'image OGEN connue a été réécrite, puis ses **968 704 octets** relus dans
Recovery, avec empreinte exacte et session complète `0bc64b14b0be22028a881db991e90f06`.

L'encodeur Rust `port/src/gpu/bifrost.rs` est maintenant commun aux surfaces
du diagnostic et à la préparation des futures surfaces natives. Il consomme
le `SurfaceDescriptor` du cœur graphique, puis valide le format RGBA8 public,
le stride, l'étendue complète des lignes, les plages virtuelles et la séparation
commandes/résultats. Les plages décrivent des mappings fournis par le BSP ;
elles ne créent aucun mapping ni droit DMA. La révision `60a00002` reste exacte.
Les contenus privés sont refusés tant que le cycle natif de révocation et
d'effacement n'est pas raccordé. Les applications n'accèdent pas à cet encodeur.
Le kit déclare donc `gen-graphics` comme dépendance directe : cette fondation
sans dépendance était déjà transitive via la HAL. Aucun contrat d'OS partagé
ne dépend du portage ; aucun service ou composant UI n'est ajouté au kit.

`LinearTexture` applique ces mêmes frontières aux sources RGBA8 : dimensions,
stride signé v6, dernière ligne complète, alignements, séparation des trois
descripteurs et absence de recouvrement avec les pixels. Le filtre et les unités
des coordonnées sont explicites. Les diagnostics texture, calque/flou et verre
utilisent cet encodeur ; leurs mots restent identiques aux références déjà
figées. Il produit **104 octets** sur la pile, dont 80 octets de descripteurs,
sans allocation ni publication GPU. La validation se fait lors de la préparation,
jamais dans un shader ou une interruption ; le futur renderer pourra retenir
ces objets avec les ressources qu'ils décrivent.

`gpu_texture_check.py` confronte 21 configurations au XML v6 épinglé, avec des
dimensions impaires, lignes rembourrées et définitions jusqu'à 1440×3120. La
limite de champ 65536×1 est aussi vérifiée, sans la déclarer capacité matérielle.
Le contrôle de shader du Lab inclut cette comparaison et lie le fichier de
référence à l'image préparée. Le cycle privé et l'allocation des mappings
restent hors de cet encodeur, et toujours non qualifiés sur la tablette.

Les bornes des jobs Fragment sont exprimées en tuiles de 16×16, tandis que les
bornes du framebuffer sont en pixels. Les deux sont calculées séparément,
y compris pour une dernière tuile partielle. Quatorze références issues du XML
v6 épinglé couvrent dimensions impaires, lignes rembourrées, définitions modernes
jusqu'à 2160×3840 et limites de champs. Le test Rust compare tous les mots et
un marcheur indépendant vérifie 64 géométries, les pixels et les gardes. Ces
cas ne sont ni des modes d'affichage mesurés ni une qualification de la dalle.

Le diagnostic matériel conserve sa réserve de **32 Kio**. Son lot prépare deux objets de 224 octets sans allocation
dynamique : **448 octets** de descripteurs CPU, conservés pendant le lot. Il ne
recalcule pas leur validation pour chaque mot vérifié et n'ajoute aucun tampon
plein écran. Le test du lot compare toute la page de commandes à une nouvelle
référence v2 issue du XML épinglé ; la référence v1 reste vérifiée séparément.
Les interruptions avant/après chaque écriture matérielle restent couvertes.

Les synthèses `dma_probe` et `tile_clear_probe` de Device Lab conservent désormais
la phase, les jobs soumis/terminés, l'erreur de traitement et de fermeture,
le dernier registre, la faute MMU et l'écart mémoire exact. Une observation
absente ou une version inconnue n'est pas remplacée par un zéro de réussite.
Ces détails facilitent l'analyse du rapport USB ; ils ne déclenchent ni nouvel
essai ni restauration, et ne changent pas les critères de qualification.

Les tests hôte disposent d'un marcheur de tables indépendant, d'un interpréteur
borné des deux types de jobs et d'injections d'échecs avant/après chaque écriture.
Ils couvrent trous, alias, réservations, résultat erroné, gardes, MMU/slot bloqué,
complétions anciennes/absentes et compteur figé/enroulé. Ils ne simulent pas les
timings électriques, le cache physique ou les errata du silicium. Le contrôle
du cœur partagé reste inchangé ; la nouvelle mécanique se limite au portage et
à son adaptateur Device Lab.

Prévoir des pages distinctes pour tables, descripteur et résultat, ainsi que
des gardes non mappées. Le premier travail ne contient aucun shader : il doit
écrire une valeur connue uniquement dans sa page de résultat, confirmer une
nouvelle complétion, l'inactivité du slot, la vidange des caches et la révocation,
puis comparer la mémoire depuis le CPU. Les écritures partielles, la commande
restée active et l'absence de complétion doivent retenir la réservation jusqu'au
reset. Un échec ne doit jamais être suivi d'une réutilisation des pages. Les
tests de faute sur page non mappée et de livraison JOB/MMU restent des preuves
distinctes, même s'ils partagent ensuite une même image de diagnostic.

Les prérequis alimentation/reset/IRQ de contrôle et les trois jobs DMA bornés
sont désormais observés. Ils n'autorisent aucune adresse applicative. Le mot MMU mesuré `2830`
décrit 48 bits virtuels et 40 bits physiques, et AS `ff` huit espaces. Ces
largeurs sont des limites du GPU, pas un droit sur toute la RAM. Le prochain
lot doit préserver les contrats suivants, avec arrêt au premier échec ; les
fautes et les IRQ de travail restent notamment à qualifier :

1. **Propriété mémoire BSP** : choisir une sous-région de la réservation noyau
   réellement transmise par LK, distincte de l'image, des piles, du heap, de la
   trace, du scanout et des réservations firmware. Son propriétaire valide les
   bornes et la disposition complète avant tout mapping ; une annonce DTB
   `alloc-ranges` n'autorise jamais cette allocation. Tables et données de test
   possèdent des pages séparées, de taille fixe, sans pixels privés ni coffre.
2. **ABI de traduction exacte** : exécuter hors ligne les deux constructeurs
   d'origine `mmu_get_as_setup` (`696c3c`, `696de8`) et leur sélection de format,
   puis `kbase_mmu_hw_configure` (`6a965c`). Ne pas mélanger les formats Mali
   legacy et AArch64, leurs attributs et leurs modes de désactivation. Vérifier
   les plafonds d'attente, les écritures partielles et la révocation après échec.
3. **Caches et état inactif** : relever la cohérence réelle, qualifier les
   états L2/tiler/shader et vérifier l'absence de tâche avant de préparer AS0.
   La cohérence des cœurs GPU entre eux ne prouve pas la cohérence avec le CPU.
   La publication des tables et la lecture de retour doivent avoir un protocole
   de cache explicite, testé avec les vrais attributs de mapping CPU.
4. **Traduction bornée** : construire des tables initialement invalides et
   n'exposer que les pages détenues. Un appelant fournit un handle et un offset
   validés, jamais une adresse physique libre. Tester dépassements, alias,
   permission d'écriture/exécution, mémoire firmware et pages de garde avant
   l'activation. Configurer/désactiver un AS ne prouve pas un accès mémoire GPU.
5. **Travail minimal et fautes** : seulement après ces portes, soumettre une
   opération hors écran avec bornes et sentinelles, comparer la lecture de
   retour, puis exercer une adresse non mappée et l'IRQ MMU. L'arrêt DMA et la
   révocation doivent être confirmés avant de réutiliser ou effacer les pages.
   La qualification des IRQ JOB/MMU est indépendante de celle de GPU/RESET.

Ces phases appartiennent au portage de cette carte et aux contrats de ressources
du cœur graphique ; aucune vue UI ne possède d'adresse MMIO ou physique. Le
laboratoire doit réunir leurs résultats dans une session et préserver les
phases non exécutées, plutôt que transformer un succès partiel en accélération.
Les interfaces sont confrontées au [format des registres Panfrost](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_regs.h)
et à la [séquence MMU](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_mmu.c),
puis à l'ABI sauvegardée de cette unité. Aucun code Linux n'est chargé sur OGEN.

La tablette possède maintenant un volume OGEN chiffré. Les essais historiques
qui restaurent l'ancien OS ne conviennent plus : utiliser la procédure de mise
à jour OGEN dans [DEVICE_LAB.md](DEVICE_LAB.md), avec rollback OGEN et sans
initialisation ni remplacement de `userdata`.

Le [compilateur Panfrost PC](../../tools/gpu-shaders/README.md) est intégré et ses
sept programmes sont compilés de façon répétable pour les deux familles
candidates. La cible de recherche G71 peut maintenant être liée au GPU_ID brut
observé ; cela n'autorise pas son chargement. Les soumissions de lecture/écriture
mémoire et les pixels hors écran sont observés ; les shaders, fautes, IRQ de
travail et le pont vers la dalle restent à qualifier.
Le cœur partagé et QEMU ne dépendent d'aucune de ces adresses
ni de ces séquences propres à la T40.

### Collecte USB autonome du diagnostic

La variante `--usb-results` ajoute un export public figé avant l'ouverture de
l'UI et du coffre. Le PC peut collecter les reçus de cette session sans photo,
puis restaurer OGEN et conserver Fastboot. Voir la procédure et les limites
dans [DEVICE_LAB.md](DEVICE_LAB.md#essai-autonome-avec-câble-conservé).
Le rapport de pixels de la session `fe0a6af9` confirme cette collecte native.
La réception d'un rapport n'est pas une preuve de retour Fastboot stable ni une
qualification de recharge sous OGEN ; ces observations restent séparées.

### Interruptions de fin de tâche

`gpu-job-irqs` conserve les deux lots DMA/pixels et leur réserve de 32 Kio.
Une preuve supplémentaire exige **six événements CPU distincts**, un pour
chaque tâche JS0. Le handler masque uniquement la source JOB, conserve le
statut et publie un événement atomique. Le propriétaire vérifie ensuite le
compteur, le statut matériel, l'inactivité et les pixels ; il acquitte DONE
hors IRQ. Une interruption répétée, tardive, absente ou en erreur invalide le lot.
La borne reste 500 ms et 100 000 passages, y compris avec timer figé.

Le transport GIC partagé aux trois lignes exactes préserve les groupes de
sécurité et les champs des autres périphériques. Pour JOB, seul INTID **292**,
sa priorité, sa route et le bit de polarité **16** peuvent changer. La route
est désactivée avant restitution de polarité. Les pages ne sont ni effacées ni
réutilisées après un arrêt DMA incertain. Six traces supplémentaires portent
version, événements et restitution (`2a0..2a5`) dans la capacité existante de 128.

L'oracle exécute l'entrée JOB et les opérations de masque du noyau original
exact sur des registres synthétiques ; les services du scheduler d'origine ne
sont pas exécutés. QEMU vérifie la boîte d'événements compilée avec six IRQ,
puis le bail sur 100 IRQ aux entrées EL1 et EL2. Ces essais ne simulent pas le
GPU. Les offsets sont aussi décrits dans les
[registres Panfrost v6.12](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/panfrost/panfrost_regs.h).
La session matérielle `2eab92dfcd6598c3acbf0920da710265`, tentative
`6a5432f5ab6274dafb178fa4535657cc`, confirme **JOB `00000603`**, DMA et pixels
`0000030f`, sans erreur de restitution. Les 110 traces publiques ont été reçues
automatiquement par USB. Elles confirment six interruptions sur INTID 292, les
536 pixels et toutes les comparaisons mémoire, puis la restitution des routes,
de la polarité et de l'alimentation. Fastboot est revenu après environ 65 s ;
l'image OGEN conservée a été réécrite et le réglage USB temporaire restauré.
Les résultats restent sous `state/devices/mt6763-tablet/gpu/job-irqs-20261110-01/`.
MMU, shaders et accélération ne deviennent jamais vrais par déduction de JOB.
Une image préparée ou un retour Fastboot ne remplace jamais ces résultats.

### Défauts de traduction et d'écriture

`gpu-mmu-faults` constitue une branche distincte après `gpu-dma`, avec export
USB obligatoire. Elle ne cumule ni le lot de pixels ni les interruptions JOB.
Elle conserve la réserve de 32 Kio, lance trois tâches valides, puis tente
deux écritures contrôlées : vers la garde virtuelle non mappée `0x101000`, puis
vers la page de résultat `0x102000` rendue en lecture seule. Les autres pages
restent NX ; aucune adresse fournie par une application n'est acceptée.

Chaque cas exige l'interruption MMU sur INTID 291, le motif d'écriture exact,
l'adresse attendue, la terminaison du travail et le retrait de l'espace AS0.
Le moteur de récupération suit l'ordre vérifié dans le pilote sauvegardé :
arrêt spécifique au drapeau de séquence, drainage, désactivation AS0, puis
acquittement du défaut. Les commandes d'arrêt sont **5 et 7**, pas la commande
générique 3, car le GPU observé possède la désambiguïsation de séquence.
Les octets des tables, gardes et résultats sont comparés seulement après
retrait confirmé. Une incertitude conserve les pages jusqu'au reset déjà armé.
Trois nouvelles tâches valides doivent ensuite prouver la reprise.

JOB et MMU partagent le propriétaire natif d'interruption `gpu_events.rs` ;
chaque ligne conserve sa boîte atomique et son bail GIC/polarité. Annuler un
événement encore attendu interdit sa réutilisation. Le diagnostic tient dans
**123 traces figées, 125 avec fin USB et retour**, sur les 128 existantes.
Les traces USB utilisent `0x300`, séparément des traces JOB `0x2a0..0x2a5`.

L'essai `gpu/mmu-faults-20261110-01/` a reçu 123 traces par USB, dont une
interruption MMU sur INTID 291 et un défaut `7c0003c3` à l'adresse `0x101000`.
Le décodeur initial attendait à tort l'accès 2 (READ) : le matériel a correctement
signalé WRITE (3). Le contrôleur a refusé ce champ, gardé les pages réservées et
utilisé le reset armé ; aucun test suivant n'a été exécuté. OGEN a été restauré,
puis relu avec empreinte complète identique par le collecteur de référence 08.

La correction conserve une comparaison stricte à WRITE=3. L'oracle exécute
désormais le décodage d'origine pour les quatre types d'accès, avec l'identifiant
de source réellement observé. La deuxième image sous `gpu/mmu-faults-20261110-02/`
a reçu le défaut et terminé le travail avec le statut `4` (TERMINATED), puis
échoué sur l'hypothèse incorrecte que l'acquittement devait remettre ce statut à
zéro. Ses 123 traces sont conservées ; le champ d'en-tête à zéro dans ce rapport
est une valeur **non lue**, pas une observation mémoire. Le retrait global n'est
pas qualifié par cet essai. OGEN a été restauré puis relu à l'identique par le
collecteur 09 (4,032 V, recharge signalée).

L'acquittement JOB échantillonne `JS_STATE`, sans exiger l'effacement de
`JS_STATUS` ; le [gestionnaire Panfrost v6.12](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/panfrost/panfrost_job.c)
lit aussi l'exception après acquittement. Le contrôleur vérifie désormais après
ACK les sources brutes, NEXT, STATE et AS0 retiré. Le statut doit être nul ou
strictement identique à l'exception terminale observée (4 ou 0x43).
Un jeton interne non copiable porte cette seule exception vers le lot suivant,
uniquement après fermeture complète et comparaison de toute la réserve. Les
entrées à froid et les autres slots exigent toujours zéro ; le jeton est
consommé à l'admission. Aucun registre supplémentaire, allocation, page ou trace
n'est ajouté. Un reset à chaque cas éviterait ce suivi mais masquerait la reprise
réelle que l'essai doit qualifier.

Les modèles couvrent le statut conservé ou effacé, STATE échantillonné à l'ACK,
un autre statut, une activité tardive et toutes les interruptions d'écriture.
La troisième image `gpu/mmu-faults-20261110-03/` confirme l'arrêt, le retrait
AS0, la fermeture du GPU et la restitution de son alimentation. Elle observe
ensuite réellement un en-tête resté `[0, 0]` après l'annulation et refuse la suite
sur cette différence mémoire (offset 20 480). L'hypothèse d'un writeback obligatoire
était incorrecte : un travail annulé par faute MMU peut laisser l'en-tête intact.

La validation admet désormais deux motifs bornés : en-tête entièrement intact,
ou statut terminal (4/0x43) avec adresse nulle ou exactement celle du défaut.
Les autres octets de la réserve restent comparés intégralement. Aucun en-tête,
même terminal, ne prouve à lui seul la complétion : l'IRQ fraîche, le défaut
attendu, le statut du slot, l'acquittement, le retrait et les tâches positives
restent obligatoires. Le rapport distingue en-tête non lu, intact et réécrit.
Les modèles reproduisent l'absence de writeback et refusent les en-têtes actifs,
DONE, partiels, corrompus ou étrangers.

La session `b88d3c57b3e28f623f4f81b6032c3020`, tentative
`280702d35deb7e2fa51c9b17bd4bc3b4`, sous `gpu/mmu-faults-20261110-04/`,
**valide la séquence complète sur la tablette** : IRQ MMU `00000203`, deux cas
`0000030f`, défauts `7c0003c3` et `7c0003c8` aux adresses exactes, puis trois
tâches valides `0000030f`. Les deux en-têtes sont restés intacts. Les 123 traces
reçues par USB confirment toutes les comparaisons mémoire, le retrait et la
restitution de l'alimentation. Aucun reset GPU ne remplace la récupération
entre les défauts et les tâches suivantes. OGEN a été restauré et Fastboot est
revenu automatiquement. Cela ne prouve ni les permissions de lecture/exécution,
ni les shaders, ni la présentation de l'OS.

## Premier fragment de confiance — vérifié sur la tablette

`gpu-shaders` est une branche isolée du lot DMA, sans défaut MMU volontaire,
tiler, texture, scanout ni stockage. Elle exécute un fragment constant magenta
compilé deux fois à l'identique avec Mesa 24.3.4 pour `60a00002`. Le manifeste
et les 192 octets sont conservés dans `port/src/gpu/shaders/` ; seules ces
instructions fixes entrent dans cette image de diagnostic. Aucun compilateur
ou pilote Mesa n'est lié au noyau.

Le propriétaire mémoire ajoute **12 Kio** à la réserve de diagnostic de 48 Kio :
une page de code entre deux pages de garde. Le GPU ne voit que la page centrale,
à `00103000`, en lecture/exécution, sans écriture. Les commandes et résultats
restent non exécutables ; le trou `00101000` reste non mappé. Les trois tâches
DMA positives précédentes doivent être retirées et vérifiées avant publication
des bindings du fragment. Une incertitude conserve les réservations jusqu'au
redémarrage déjà armé, sans effacement ou réutilisation anticipée.

Le fragment utilise le chemin v6 « pre-frame » sur les deux rectangles de
17×17 et 13×19. Le fond d'effacement est vert et le résultat attendu magenta :
un effacement sans exécution de shader échoue. Les 536 pixels, les marges,
tables, descripteurs et les 12 Kio de code/gardes sont comparés après retrait.
Six interruptions JOB distinctes, l'arrêt du GPU et la restitution de son
alimentation restent obligatoires. Les bindings Rust sont comparés au schéma
XML v6 épinglé, avec les formats/preloads produits par le compilateur.

Les résultats occupent `2e0..2ec` dans le journal existant de 128 entrées.
Device Lab distingue exécution du fragment, intégrité mémoire, livraison IRQ
et présentation. Cette étape ne suffit pas à activer le compositeur ni à
autoriser une installation permanente. La session `52ab69824f446eaff936ce2d9181dce8`
du 10 novembre a confirmé les 536 pixels, les six IRQ JOB, les gardes, l'arrêt
et la restitution de l'alimentation. Les 113 mesures et leur analyse sont dans
`state/devices/mt6763-tablet/gpu/flat-shader-20261110-01/`. Le contrôle de référence
`post-shader-20261110-12` a ensuite confirmé les 968 704 octets de BOOT restaurés,
avec la même empreinte SHA-256 que l'image connue. Aucun gain de FPS n'en est déduit.

## Textures, interpolation et paramètres — vérifiés sur la tablette

`gpu-textures` réutilise ce propriétaire de tâches, sa fermeture et ses IRQ.
Sa capacité supplémentaire est explicite : un shader fixe lit une texture RGBA8
avec des coordonnées interpolées et multiplie sa couleur par un vecteur UBO.
Les deux sources de 17×17 et 13×19 varient sur les deux axes ; les facteurs
`(1,0,1,1)` et `(0,1,1,1)` permettent une comparaison exacte des 536 pixels,
sans tolérance masquant un mauvais format ou une mauvaise coordonnée.

Cette branche ajoute **4 Kio** au diagnostic de fragment, soit **64 Kio** au
total (16 Kio de tables initiales, 32 Kio commandes/résultats, 16 Kio code/source/gardes).
La source est mappée en lecture seule et non exécutable à `00101000`, uniquement
dans cette variante. Le diagnostic de fautes et le fragment constant conservent
leur trou non mappé à cette adresse. `00104000` reste non mappé. Les 16 Kio sont
comparés après retrait, y compris la source et ses marges. Code RX et résultats
RW/NX restent distincts ; aucune donnée applicative n'est accessible.

L'oracle XML épinglé vérifie sampler, texture linéaire, varying, terminateur de
préchargement, UBO et formats. Le résultat version 2 ajoute la liaison source
`2ed` sans augmenter les 128 entrées du journal. L'admission permanente rejette
les marqueurs de ces diagnostics. Présentation, compositeur, filtres et cycle
de vie restent à qualifier séparément sur le matériel.

La session `87a96fcac9765745b51588a8baf21886` a confirmé les 536 pixels,
l'intégrité du code, des sources et des gardes, les six IRQ JOB, le retrait
des pages et la fermeture électrique. Rapport et analyse :
`state/devices/mt6763-tablet/gpu/sampled-shader-20261110-01/`.
Après l'acquittement de la restauration BOOT, la liaison hôte a cessé de répondre
pendant la relecture du réglage USB de charge. Après récupération du contrôleur
USB hôte et réinitialisation de la session Fastboot, Device Lab a terminé cette
restitution. Le collecteur `post-textures-20261110-13` a confirmé les 968 704
octets et l'empreinte complète de BOOT restauré. Recovery a relevé 4,092 V,
25 °C et 0,969 à 1,0052 A de charge. Ce sont des mesures du système de référence,
pas une qualification de la recharge native d'OGEN.

## Composition et flou du système — vérifiés hors écran sur la tablette

`gpu-effects` regroupe deux programmes réels du compositeur, `layer.frag.tgsi`
et `blur.frag.tgsi`, compilés de façon reproductible pour le GPU observé. Les
384 et 1 760 octets de code partagent la page RX, à deux offsets alignés et
sans chevauchement. Les sources TGSI, binaires, métadonnées et pixels attendus
participent à la liaison de l'image et à ses contrôles hors ligne.

Le lot garde les **64 Kio existants**, trois tâches DMA préalables et deux
surfaces publiques de 17×17 et 13×19. La première exerce coordonnées, découpage
et opacité 0,5 avec des composantes paires, pour une comparaison exacte. La
seconde exerce le filtre horizontal du système, ses 17 échantillons bilinéaires,
ses paramètres UBO et le clamp aux bords. Aucun tiler, scanout, stockage ni
pixel applicatif n'est accessible. Aucune allocation ni calcul flottant CPU
n'est ajouté au diagnostic natif.

La référence CPU est calculée hors ligne depuis le filtre TGSI. Une tolérance
fixée **avant l'essai**, d'une unité UNORM8 par composante RGB, concerne seulement
les 247 pixels terminés du flou : elle couvre les arrondis du filtre/ISA. Alpha,
opacité, découpage, marges de lignes, sources, commandes, code et gardes restent
exacts. Le maximum réellement observé est enregistré ; un écart plus grand
arrête le lot. Le schéma version 3 exige ce reçu (`2ee`), les deux programmes,
536 pixels, six IRQ JOB, le retrait des pages et la fermeture électrique.
La version 2 des textures ne reçoit aucune tolérance.

Les modèles vérifient les descripteurs complets contre le XML v6 épinglé,
leurs alignements et l'absence de chevauchement. Ils injectent notamment un
clip ignoré, une mauvaise opacité, des coordonnées erronées, un flou omis et
une source corrompue. Ils interprètent la sémantique des shaders, **pas leur
ISA matérielle**. La réussite hors ligne ne qualifie donc ni ces effets sur
la tablette ni leur intégration à la présentation de l'OS.

Le 10 novembre, la session `870b21ce4fb76eabaab921a659995703`, tentative
`2d8717fbe07da823a093df04be9ea5ae`, a reçu **115 traces par USB** et confirmé
les deux programmes sur le matériel : découpage/opacité exacts, 536 pixels
contrôlés et erreur RGB maximale **1/255** pour le flou, dans la tolérance
prédéclarée. Les sources, marges, commandes, code et gardes sont restés intacts.
Les six IRQ JOB, le retrait AS0, l'arrêt GPU et la restitution de l'alimentation
sont confirmés. Le retour automatique en Fastboot, la réécriture d'OGEN et la
restitution du réglage de charge sont terminés ; la relecture BOOT suivante
a confirmé les 968 704 octets et l'empreinte de l'image restaurée
(`reference-probes/post-effects-20261110-14`). Ses mesures de 4,212 V dépassent
la borne de référence actuelle de 4,200 V : cette observation ne permet pas
à elle seule d'admettre un nouvel essai. Rapport et analyse :
`state/devices/mt6763-tablet/gpu/compositor-effects-20261110-01/`.
Les autres programmes, la géométrie, la présentation et le fonctionnement
continu du compositeur ne sont pas qualifiés par ce test hors écran.

## Dégradés arrondis et réfraction — validation hors écran

`gpu-materials` regroupe `ui.frag.tgsi` et `glass.frag.tgsi` du système, compilés
pour le même GPU. Les programmes de 1 936 et 1 856 octets occupent deux régions
RX disjointes à +0 et +1 984, avec leurs gardes d'alignement et de prélecture.
Le budget total reste **64 Kio**, sans mémoire privée applicative ni tiler.
Les deux rectangles de 17×17 et 13×19 exercent rayon, dégradé, antialiasing,
réfraction, reflet, teinte et échantillonnage bilinéaire aux bords.

Le programme hôte borné `gpu_fragment_reference.py` lit les sources TGSI
réelles : au plus 512 instructions, huit entrées, seize temporaires et huit
niveaux conditionnels, sans boucle ni code Python fourni par le shader.
Il ne s'exécute jamais dans le noyau. Les pixels et le masque de fragments
produits sont figés dans l'image, puis recalculés par le contrôle hors ligne.
La page de commandes immuable est également comparée aux descripteurs du XML
v6 épinglé. Le modèle Rust décode ces commandes et possède un calcul scalaire
distinct ; aucune de ces références n'émule l'ISA Bifrost.

Avant tout essai matériel, le schéma **4** fixe une tolérance maximale d'une
unité UNORM8 sur les composantes **RGBA des seuls fragments produits**. L'alpha
de l'antialiasing est inclus ; les fragments rejetés, demi-mots inutilisés,
marges, sources, code et commandes restent exacts. Le reçu `2ef` porte les
536 pixels contrôlés et l'écart maximal. Il est interdit dans les versions
antérieures ; le reçu de flou `2ee` est interdit dans cette version. Une valeur
attendue modifiée, un reçu absent ou un écart non déclaré interdit la réussite.

Les modèles injectent rayon, dégradé, réfraction et coordonnées erronés, source
ou garde corrompue, fragment non exécuté et défaut MMU. Ce lot ne qualifie pas
encore le rendu du système : présentation, mélange des couches, géométrie et
cycle continu restent à exercer séparément. Il ne peut pas être inclus dans
une image permanente ni activer une accélération par simple métadonnée.

La session **`ea5fc73aae00efdddbe18a8d7855a684`**, tentative
`73165f913e7cb64ab8aac8521e2af7fa`, a confirmé les deux programmes sur la
tablette le 10 novembre : bilans DMA et shader **`30f`**, six IRQ JOB (**`603`**),
536 pixels et écart RGBA maximal **1/255**, dans la tolérance préétablie.
Les fragments rejetés, marges, sources, descripteurs, code et gardes sont exacts.
AS0 a été retiré, le GPU arrêté et son alimentation restituée. Le rapport
automatique et l'analyse sont dans
`state/devices/mt6763-tablet/gpu/compositor-materials-20261110-02/`.

Le retour Fastboot et la restitution de BOOT/réglage de charge sont terminés.
La relecture suivante (`reference-probes/post-materials-20261110-17`, session
`5ade2bdc211620517906efcc5feb0d4b`) confirme les **968 704 octets** de l'image
OGEN réservée et son SHA-256 exact. Elle mesure 4,219 V et 25 °C sous charge ;
elle ne satisfait pas la borne de référence de 4,200 V pour un nouveau test.
L'essai matériel avait été admis sur la lecture précédente de **4,150 V**,
une observation Fastboot rafraîchie et les autres admissions du Lab.

## Entrées géométriques compactes — préparation du compositeur

`bifrost/geometry.rs` consomme les attributs du contrat
`gen_graphics::instance` : **88 octets par primitive**, sept attributs et quatre
coins communs. `QuadInputs` prépare les descripteurs pour un lot de 1 à 8 192
instances sans développer les sommets ni convertir les données en flottants
sur le CPU. La mémoire de préparation est **144 octets**, indépendante du nombre
d'instances, sans allocation. La taille des données et celle des champs matériels
restent contrôlées avant encodage. Les sources, coins et descripteurs sont bornés,
alignés et séparés ; les données privées et autres révisions GPU sont refusées.

Les tests confrontent tous les mots au XML v6 épinglé pour huit tailles de lot
et parcourent chaque sélection de sommet/instance jusqu'à la limite de scène.
Le Lab lie aussi cette référence à ses contrôles. Cette préparation n'émet
**aucun job Vertex/Tiler** et ne les déclare pas qualifiés. Leur prochaine
intégration doit apporter le propriétaire JS1, les sorties de sommets, le tas
du tiler et leur retrait avant présentation. Le partage de ces buffers avec
`RenderDevice`/`Presenter` conserve le `FrameQueue` commun ; il ne doit pas
introduire une seconde boucle de présentation ni remplacer une erreur par une
copie CPU de toute l'interface.

## Programme de sommets — exécution hors écran qualifiée

`gpu-vertices` utilise le programme **réel** `ui.vert.tgsi`, compilé en 1 488
octets pour le G71, les entrées compactes communes et deux commandes Vertex
isolées sur JS1. Le premier lot contient un rectangle, le second deux, soit
12 sommets. Les coordonnées de position et les huit sorties par sommet
représentent **432 composantes vérifiées exactement** ; les cas utilisent des
valeurs représentables exactement et n'ajoutent aucune tolérance flottante.
Les cas couvrent les entrées ordinaires, Q8 et atlas. Les sorties, gardes,
descripteurs, constantes, données et code restent séparés dans l'arène de
64 Kio déjà réservée. Aucune image privée ni chaîne de jobs libre n'est admise.

L'autorité JS1 est distincte de l'autorité fragment : deux adresses de
commande autorisées, affinité et configuration bornées, fin JOB bit 1. Le
propriétaire d'IRQ ne reçoit cette capacité que dans cette variante. Les
anciens propriétaires restent limités à JS0 ; un événement du mauvais slot
est refusé. Les chemins de faute, de flush, de retrait MMU et de restitution
d'alimentation restent communs.

`gpu_vertex_check.py` construit les commandes selon le XML v6 épinglé et les
résultats sémantiques CPU indépendants. Le modèle Rust interprète formats,
diviseurs, strides, constantes, transformation et adresses de sortie ; il ne
copie pas une image attendue et n'émule pas l'ISA du GPU. Les injections
couvrent sommet absent, position/varying erroné, source ou garde corrompue,
blocage, mauvaise IRQ, en-tête absent et capacité JS1 incompatible.
Les oracles du pilote original vérifient aussi la soumission JS1 et les
interruptions de ce slot avec registres simulés.

Le reçu shader **version 5** conserve les bilans communs et ajoute `2f0` pour
la comparaison des 432 composantes. Le reçu JOB version 2 impose le bit JS1 ;
les anciens reçus restent stricts pour JS0. Le décodeur rapporte 12 sommets et
**zéro pixel présenté**, sans déclarer tiler, scanout ou accélération active.
Le premier essai matériel est enregistré dans
`state/devices/mt6763-tablet/gpu/compositor-vertex-20261110-03/`. Les commandes
ont terminé, mais les positions ne correspondaient pas à l'oracle : −4 devenait
−1 065 353 216 et 8 devenait 1 090 519 040. Ces valeurs correspondent aux bits
float réinterprétés comme entiers par le shader. Le frontend TGSI déclarait les
entrées en `vec4`, déclenchant une conversion native avant l'instruction `I2F`.
Le contrat typé du compilateur corrige cette entrée ; l'oracle des **432
composantes exactes reste inchangé**. Le binaire corrigé reste de 1 488 octets,
64 registres et zéro TLS/WLS, et sa nouvelle empreinte est épinglée. La capture
d'échec et les preuves de restauration sont conservées.

La session **`caa191d80fbde7875ae5557eb64bdab0`**, tentative
`0a94fbe96f85850e418a39ea34bcc85a`, a confirmé la correction sur la tablette :
**12 sommets, 432 composantes exactes**, trois commandes terminées, six IRQ JOB
sur les deux lots, aucun écart dans les sources, commandes, code ou gardes.
Le retrait de l'espace d'adressage, l'arrêt GPU et la restitution du rail sont
confirmés. Le retour Fastboot et la réécriture de l'image OGEN réservée ont
terminé. Les preuves sont dans `gpu/compositor-vertex-20261110-04/` sous le
dossier d'état de cette carte. Cela qualifie les sorties de sommets publiques ;
le tiler, le compositeur persistant et la présentation restent à qualifier.

## Mémoire du tiler — préparation bornée

`bifrost/tiler.rs` prépare les descripteurs v6 du tas et du contexte, sans
soumettre de commande ni créer de mapping. L'appelant fournit deux propriétaires
distincts : mémoire de travail et état mutable. Le budget du tas est explicite,
aligné par pages et borné par son propriétaire ; les deux descripteurs sont
alignés à 64 octets, ne se chevauchent pas et restent entièrement dans l'état.
Seuls le GPU `60a00002`, ses capacités tiler `809` et des données publiques sont
acceptés. Les limites d'encodage de dimensions ne constituent pas une promesse
que le tas suffira à une scène.

La préparation utilise **240 octets fixes**, sans allocation ni tampon de
pixels. Les listes de primitives, poids et champs internes commencent à zéro.
Les huit niveaux de hiérarchie suivent le contrat JM v6 épinglé, avec retrait
du plus petit niveau à partir de 4 096 pixels. Aucun en-tête de tas CSF n'est
transposé à ce GPU. Huit fixtures issues du XML indépendant couvrent notamment
les bords 4 095/4 096, les dimensions maximales et les budgets de tas ; les tests
Rust ajoutent débordements, collisions, fins de plage et contenu privé.

Ce code est une **préparation**, pas un tiler matériel déjà validé. Le futur
propriétaire de soumission devra garder tas et contexte vivants jusqu'au retrait
des jobs de géométrie et de fragments, traiter l'épuisement comme une erreur
bornée et interdire toute réinitialisation de l'état encore détenu par le GPU.
Le Lab inclut cette ABI dans les contrôles hors ligne ; aucun résultat de ce
test n'accorde une autorité DMA, de présentation ou d'installation.

## Rectangles par sommets, tiler et fragments — qualification en préparation

Le mode explicite `gpu-raster` relie les programmes système `ui.vert` et
`ui.frag`, sans shader de substitution. Après les trois contrôles DMA, il
exécute un job Vertex et un job Tiler sur JS1, puis un job Fragment sur JS0.
Les six complétions sont séparées ; aucun graphe ni pointeur fourni par une
application n'entre dans ce parcours. Le marqueur du binaire, les capacités
du plan et les écritures MMIO permises désignent ce mode uniquement. Les images
permanentes le refusent.

`bifrost/varyings.rs` relie les neuf sorties du vertex aux huit entrées du
fragment, avec positions SNAP4 et attributs float32. Il prépare 224 octets
fixes. `bifrost/raster.rs` prépare 296 octets pour le job et son viewport.
Ces **520 octets** ne dépendent pas du nombre de rectangles : huit références
indépendantes issues du XML v6 couvrent de 1 à 8 192 instances. Ils ne donnent
aucun droit de mapping. Le lot concret conserve aussi les encodeurs d'entrées
et de framebuffer ; il ne reconstruit pas les descripteurs par mot ni par pixel.

L'essai conserve les réservations AS vide de 16 Kio et DMA de 32 Kio. La
révision 2 réserve **544 Kio** pour les shaders et le travail, soit **592 Kio au
total** : code GPU RX, entrées RO/NX, sorties de sommets RW/NX, état du tiler
RW/NX, tas fixe de **512 Kio** RW/NX et gardes non mappées. Les 134 feuilles GPU
n'incluent ni firmware, ni tables, ni coffre, ni framebuffer affiché. Le verrou
de drainage MMU couvre le mégaoctet virtuel contenant ces feuilles ; les trous
restent non mappés. La revendication physique inclut les deux pages de garde
finales et refuse toute collision jusqu'à `480a8000` exclus. L'épuisement du tas
ne peut ni étendre les mappings ni relancer automatiquement le job.

Un rectangle rouge de 13×11 pixels est recoupé dans une surface verte de
19×17, avec stride de 128 octets et début à +256. Le CPU compare exactement
les **323 pixels**, les 144 composantes de sommet, les commandes, le padding,
les sources, le code et les gardes après arrêt des jobs, drainage, extinction
shader/tiler, retrait AS0 et arrêt L2. Les curseurs du tas restent bornés à leur
propriétaire ; son contenu interne est mutable, pas présenté comme une sortie
déterministe. Les modèles hôte injectent défauts de géométrie, pixels, gardes,
curseurs et arrêt, ainsi que les interruptions avant/après chaque écriture MMIO.
Ils ne simulent ni les instructions Mali ni leur cache physique.

Le reçu shader **v7** distingue ce lot des fragments isolés, des sommets v5 et
du premier essai raster v6 à 16 Kio. Le marqueur binaire devient
`OGEN_NATIVE_GPU_COMPOSITOR_RASTER_PROBE_V2`. Le reçu contient le budget exact,
les deux curseurs du tas après retrait et leur occupation finale calculée.
Ces curseurs restent inconnus en cas de défaut de pixels, de garde ou de
retrait ; l'occupation finale n'est ni une mesure de pic ni un minimum garanti.
Le décodeur conserve la lecture stricte des captures v6 historiques, sans
transformer leurs résultats en validation de cette nouvelle image.
Un succès exige aussi le reçu d'interruptions v3 (JS1 puis JS0), la restitution
de la route CPU et la fermeture du domaine GPU. Il peut qualifier le dessin
du rectangle et les bornes du tas ; **jamais** la présentation, la texture,
les scènes privées, la cadence ou une installation permanente par transitivité.
Le Lab conserve les contrôles et les résultats bruts par session sous le dossier
de cette carte. La révision 2 a depuis passé l'essai physique décrit ci-dessous.

### Premier essai raster et budget corrigé

Le 10 novembre, la session `87962cb0f15f63ecf65190c9b566a34f` a complété
le lot DMA et le sommet natif, puis échoué sur le job Tiler avec le statut
`60` (épuisement mémoire). Aucun job Fragment n'a été envoyé. Le GPU n'ayant
pas confirmé son retrait, les réservations et l'alimentation ont été conservées
jusqu'au reset système armé ; aucun readback incertain n'a été déclaré exact.
Le rapport USB et sa liaison à l'image sont conservés dans la campagne
`20261110-091518-414ace85`, tentative `e72eca2bd87241e9972b33f00fd1cc7a`.
La relecture Recovery `c8da4d44692262031cb89a6a5f4c248b` confirme ensuite
les 968 704 octets de l'image OGEN réservée (`BOOT match: 1`).

La nouvelle réserve ajoute **496 Kio** au budget initial de 96 Kio ; elle est
préallouée avant publication et n'ajoute aucune allocation en interruption.
Ce choix est un budget de qualification, pas une estimation du minimum matériel.
Une croissance à la demande introduirait allocation, remapping et reprise après
OOM avant leur qualification ; elle est donc exclue de ce diagnostic.
La réserve de production Panfrost de 128 Mio et ses extensions par blocs de
2 Mio ne sont pas copiées pour ce seul rectangle. Le nouveau reçu permettra de
mesurer l'occupation effective, sans réduire les 323 pixels ni les contrôles.
La taille n'explique pas à elle seule toute erreur possible de descripteur :
seul un nouvel essai complet peut confirmer cette correction.

Références consultées : l'enum `DRM_PANFROST_EXCEPTION_OOM` du
[pilote primaire Linux](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_device.h),
et les descripteurs/initialisations de `pan_jm.c` et `v6.xml` dans l'archive Mesa
verrouillée par le dépôt. Les tests hôte couvrent les extrémités du nouveau tas,
ses gardes, les collisions de réservation, l'OOM, les curseurs inversés/hors
limites et les interruptions de chaque écriture ; ils ne prouvent pas sa
consommation réelle sur Mali.

### Rectangles vérifiés sur la tablette

La session `112a7a0ca4d2ec2acb18797863e76b45` du 10 novembre valide le lot
complet de la révision 2, image SHA-256
`d368bda5526bb41fc6414955583cd34d1e01788492c20ff4a3e892cfbe2b8c8e`.
La tentative `f93805f446ebb8d5e440b27b983ea7ca` conserve son rapport USB brut
dans la même campagne. Les trois commandes Vertex/Tiler/Fragment sont terminées,
avec six interruptions observées en comptant les trois commandes DMA initiales.
Le reçu shader v7 vaut `30f`, les **323 pixels** et **144 composantes de sommet**
sont exacts, et code, entrées, padding et gardes sont inchangés. Le retrait AS0,
l'arrêt GPU et la restauration électrique sont confirmés sans erreur.

Les curseurs après retrait sont `10a100` et `186000`, soit **16 640 octets**
occupés dans les 512 Kio réservés. Cette occupation finale dépasse à elle seule
le budget initial de 16 384 octets ; elle ne mesure pas le pic pendant le rendu.
Le Lab a reçu le rapport, constaté le retour Fastboot et restauré l'image OGEN
réservée ainsi que la politique USB d'origine. La relecture de BOOT via Recovery
reste une preuve distincte, liée à sa propre session.

Ce succès autorise à poursuivre le pilote persistant et la présentation. Il
ne constitue **ni une image présentée sur la dalle, ni une mesure de FPS, ni une
installation de l'interface accélérée**. Les scènes privées et la recharge
native restent à qualifier avant l'installation permanente.

### Préparation du raccordement à la dalle

L'audit `graphics --snapshot` du Lab inclut désormais `scanout_check.py` : il
exécute dans l'émulateur hôte les routines d'adressage, d'état et de sélection
des couches OVL0 du noyau original exact. Les **28 cas de contrôle** et les
**22 conversions de format** sont vérifiés sans redémarrer la tablette. Les
écritures éventuelles restent dans un registre synthétique en RAM hôte. Une
empreinte ou une table de symboles différente est refusée avant l'émulation.

`scanout_irq_check.py` complète cet audit par dix états IRQ injectés dans le
gestionnaire original exact : il vérifie la lecture d'INTSTA et l'écriture de
son complément, sans confondre ce protocole avec un registre W1C. Les fonctions
de sélection du module, de journalisation et de réveil logiciel sont des stubs
explicites ; aucune interruption matérielle ni cadence d'affichage n'est simulée
comme une preuve native. L'exécution reste bornée à 20 000 instructions par cas,
avec écritures limitées au registre synthétique, au scratch et aux deux compteurs
logiciels exacts. Ce test prépare le gestionnaire Rust sans le rendre actif.

Ce contrôle conserve les bits des autres couches, distingue les quatre adresses,
et valide les deux états déclarés inactifs par le pilote d'origine. L'adresse
lue, le bit d'activation et l'état inactif ne sont pas assimilés à un acquittement
de présentation ou à un retrait du lecteur. Le contrat retourne explicitement
`presentation_authorized=false` : synchronisation, mapping entre GPU et dalle,
format observé et restitution restent à qualifier dans le futur présentateur
BSP. Les formats simulés ne sont pas annoncés comme le format actif de la tablette.

L'image raster ajoute `display-inherited-read-only-v1` dans **le même
démarrage USB isolé** : 54 lectures OVL0, sans écriture de registre, attente,
activation d'IRQ ou allocation. Les 27 champs couvrent les contrôles globaux et
les quatre couches (format brut, taille, destination, stride et adresse de bus),
y compris les couches désactivées. Deux lectures comparent la configuration ;
les états IRQ/FLOW, susceptibles d'évoluer, restent des échantillons bruts.
Cette égalité ne garantit ni une capture atomique ni l'absence d'un changement
intermédiaire, et les adresses de bus ne deviennent jamais des pointeurs CPU.

Le contrat Rust est dans `port/src/scanout/observation.rs`, l'accès natif dans
`core-preview/runtime/scanout_observation.rs`, le décodeur dans `scanout_result.py`.
Le format ajoute neuf enregistrements (`310..318`) : version/état, 28 mots dont
un réservé nul, puis les bornes temporelles. Le lot complet utilise 127 des 128
entrées existantes, retour final compris ; la capacité du journal ne change pas.
Un reçu incomplet ou incohérent ne produit aucune configuration complète. Le
marqueur est refusé dans une image permanente ou hors diagnostic USB raster.
Le contrôle d'image exige aussi `original-display-control-abi`. Cette collecte
est **mesurée sur la tablette** par la session
`7fe81aca244830e3bf08c43ad4ae9c95`, image
`57420da959e2dfed480c588826e8922230ba8bdec820b0e68aaffb8b7904623c`.
Les deux captures sont égales : OVL0 actif, couches **0 et 3** actives, chacune
800 × 1280 avec stride 3200, adresses de bus `7f140000` et `7f528000`.
Le contrôle brut est `21ff` (code de format 2, swaps désactivés). Les 138 ticks
à 13 MHz mesurent les lectures, pas la cadence de l'écran. Ce lot a aussi
confirmé le raster `30f` et la restitution GPU ; OGEN et le réglage USB ont été
restaurés. Le reçu complet reste dans le dossier privé de l'unité.

### Fins de trame OVL0 — préparation native isolée

Le diagnostic `display-irqs` utilise le lot d'effacement GPU déjà qualifié et
une admission distincte `display-frame-irqs-v1`. Il mesure 16 interruptions
OVL0, avec un délai total d'une seconde et au plus 10 millions de tours bornés
par échantillon. Il n'exécute aucune attente dans l'ISR. Chaque interruption
masque la source, lit et acquitte le statut puis publie un compteur temporel ;
les huit enregistrements sont encodés après la mesure. Le lot complet utilise
123 des 128 entrées existantes, sans agrandir le journal ni ajouter de surface.

`interrupts/line.rs`, `interrupts/spi.rs` et `interrupts/polarity.rs` centralisent
les baux GPU et écran. Chaque transport ne peut modifier que sa ligne, avec
INTID 246 et banque de polarité `0c530638` pour OVL0. Le noyau d'origine exact
est exécuté hors ligne pour contrôler l'acquittement et cette polarité. Le
transport GPU conserve strictement son ancienne liste de registres autorisés.

Le diagnostic conserve INTEN, les bits de polarité et la route GIC, puis vérifie
leur restitution ainsi que tous les champs de configuration OVL0. Il ne modifie
ni adresse, couche, DSI ni mutex. Les essais hôte injectent aussi les erreurs
avant/après chaque accès à la source. Une saturation, un underflow ou un reçu
incomplet interdit le succès. Les autres statuts bruts sont conservés ; leur
observation ne qualifie pas la santé de toute la chaîne d'affichage.
Une fin de trame OVL0 ne prouve ni vblank de dalle, ni mapping GPU→écran,
ni retrait d'un ancien lecteur. Ces autorisations restent explicitement fausses.
La session **`1a0496767a7bbd3b4f5e2e4c9faed183`**, tentative
`da9c61b7c55abdbc8361b6fb48ee41d2`, a confirmé ce diagnostic sur la tablette
le 10 novembre. Le code vaut **`1003`** : 16 IRQ reçues, intervalle minimal
205 941 ticks et maximal 205 946 ticks à 13 MHz, soit **15,8416–15,8420 ms**.
Ce sont les intervalles du contrôleur OVL0, pas des FPS de l'interface.
INTEN est restitué à `201e`, la polarité et la route GIC sont restaurées, et
tous les champs de configuration OVL0 sont identiques. Le statut brut cumulé
est `4003` ; aucun underflow n'a été observé pendant cette série bornée.
Le rapport USB contient 121 traces. OGEN et le réglage USB ont été restaurés,
Fastboot est revenu ; la relecture de BOOT reste une étape distincte.
Les preuves sont dans `state/devices/mt6763-tablet/gpu/display-irqs-20261110-05/`.

### Inventaire groupé du chemin de présentation

Le lot distinct `display-path` ajoute à `display-irqs` une lecture de 38
registres, répétée deux fois : ports OVL0/RDMA0 du LARB0, configuration RDMA0,
DSI0 et quatre mutex d'affichage. Il conserve tous les mots et un masque des
changements, y compris les statuts dynamiques. Aucun registre n'est écrit par
cette collecte. Les adresses viennent exclusivement du BSP, avec validation du
DTB exact avant l'accès ; aucun balayage des espaces MMIO n'est effectué.

`scanout_path_check.py` exécute hors ligne les fonctions originales de dump et
la sélection du champ de traduction LARB, avec horloge, verrous et journalisation
simulés. Il vérifie les huit cas de configuration des ports 0/3 et la présence
des registres retenus dans les trois dumps. Cela ne prouve ni une traduction
native, ni le retrait d'un lecteur, ni une présentation à la dalle. Le résultat
reste séparé de l'autorisation du présentateur et de l'installation permanente.

La collecte ajoute douze traces. Le budget du journal BSP passe de 128 à 144
entrées : +384 octets de stockage des événements et +1 248 octets par copie
encodée temporaire, sans nouvelle surface ni allocation par frame. Le lot complet
réserve 135 entrées avec sa restitution, sous les 16 Kio du transport USB et dans
la réservation RAM-console existante. Les anciens rapports restent décodables.
Le test de capacité conserve toutes les traces GPU, d'affichage et de restitution ;
aucune trace précédente n'est supprimée pour faire tenir le lot. Ce diagnostic
reste exclu des images permanentes et des autres périphériques.
Ce diagnostic reste interdit dans une image permanente et ne qualifie pas
le changement de tampon, le lecteur précédent ou l'accélération de l'UI.


La session `87d3afbdbb1af5259166cd2b55f7b414` a confirmé ce lot sur la
tablette le 10 novembre, tentative `fe6cebc86068f0efa1088dcf8eddee02`.
Les 133 traces ont été reçues et conservées sous forme brute avant décodage.
Les 76 lectures du chemin sont égales : LARB0 OVL0/RDMA0 à `2` (traduction
désactivée), RDMA0 en liaison directe (`GLOBAL_CON=101`), DSI0 à `MODE=3`.
Seul le mutex 0 est actif : `EN=1`, `REQ=0`, `RST=0`, `SOF=41`, `MOD=fe601`.
L'observation dure 200 ticks à 13 MHz ; ce n'est pas une mesure de FPS.
Les 16 IRQ OVL0, l'arrêt GPU et la restauration de son alimentation sont
confirmés dans ce même lot. La relecture de BOOT après restauration est
conservée séparément dans `reference-probes/post-display-path-20261110-34/`.

### Changement de tampon — essai groupé isolé

`display-update` ajoute huit traces au lot précédent, soit au plus **143/144**
entrées, sans surface ni allocation supplémentaire. `scanout/update.rs`
possède un bail asynchrone : demande, acquisition, sélection, restitution,
libération. Les lectures du chemin exact précèdent toute écriture. La version
initiale limitait les écritures à `MUTEX0_REQ`, `OVL0_L0_ADDR` et `OVL0_L3_ADDR`.
Les seuls buffers sélectionnables sont les trois emplacements publics déjà
réservés par le BSP. La troisième surface contient déjà le tableau public.
Aucune adresse issue d'une application ou d'un registre ne devient un pointeur CPU.

L'essai vérifie l'acquittement du mutex et le prédicat d'inactivité OVL original
avant de sélectionner le troisième tampon. Il observe deux IRQ fraîches,
reprend le mutex, rétablit les deux adresses d'origine puis observe deux
autres IRQ. Demande/libération sont bornées à 50 ms chacune, avec plafond
d'itérations indépendant de l'horloge. L'attente n'existe que dans ce démarrage
public isolé ; la primitive réutilisable ne boucle pas et n'alloue pas.
Une écriture incertaine conserve l'intention de restauration. Si la restitution
ne peut être prouvée, le tableau cesse d'écrire dans le framebuffer mais le
rapport USB reste exporté avant le retour indépendant en Fastboot.

La séquence d'acquisition s'appuie sur les registres observés de cette carte et
le [contrat MediaTek du noyau Linux](https://github.com/torvalds/linux/blob/master/drivers/soc/mediatek/mtk-mutex.c)
(demande et acquittement bit 1). Aucun code Linux n'est lié à OGEN.
Le modèle teste les chemins incomplets et pertes d'acquittement. Son succès
ne qualifie pas le matériel. Il ne donne
aucune autorisation de présenter des pixels privés, aucune mesure de vblank,
ni validation du chemin GPU vers l'écran ou de l'accélération de l'UI.

L'essai du 10 novembre, session `eab60460cc156a0189a6c1df420dbc81`, image
`4e54cfc44c6d1652ff0bd130828d7debc3d2ed3b9642bf4439f1d96e8535ed1b`,
a reçu ses 141 traces par USB puis est revenu en Fastboot. Les 16 IRQ OVL
et leur restitution restent validées. L'acquisition du mutex a expiré :
code `0x53000000`, registre `0x14016024`, valeur zéro. Aucune adresse de
tampon n'a été changée. La restitution est confirmée dans le diagnostic
(`flags=0x201`) et les octets BOOT réservés sont relus dans la session
Recovery `724947c0c81d455006ba8ae87ce0b2a7` (`BOOT match=1`).

La correction suivante reprend le protocole d'activation **vérifié dans le
firmware exact sauvegardé** : `MUTEX_CFG=0`, puis `MUTEX0_EN=1`, avec
barrière après chaque écriture, avant la demande d'acquisition. L'adresse
`0x14016008` est la configuration d'horloge (DCM), et non un registre de debug.
Le [pilote MT6763 publié par Volla](https://github.com/HelloVolla/android_kernel_volla_mt6763/blob/halium-9.0/drivers/misc/mediatek/video/mt6763/dispsys/ddp_mutex.c)
documente cette désactivation de DCM. L'oracle hors ligne exécute les 16
combinaisons de mutex 0–3, configuration 0/1 et activation 0/1, dans la fenêtre
bornée `ddp_mutex_enable` de notre firmware ; les seules écritures attendues
sont CFG=0 puis EN=1. Aucun code de référence n'est lié à OGEN.

Le bail Rust conserve la configuration d'origine, refuse toute autre valeur et
la restitue après confirmation de REQ=0, y compris après un acquittement perdu
pendant l'initialisation. Le marqueur de restitution n'est publié qu'après
relecture. Les huit traces existantes, version 2, transportent les configurations
initiale/finale sans augmenter les 144 entrées du ring. Huit tests de modèle
couvrent ces étapes et leurs erreurs ; le décodage refuse toute réussite avec
configuration non restituée. Cet essai est clos par le résultat ci-dessous.

### Résultat du mutex et mise à jour des registres préparés/actifs

La session `ad9dfa82371bf489260b8bc556ad3b19`, image
`2522ca4544f5c0e908d822598af953857534a3d8efb99d619739b9627a18615f`,
confirme encore `0x53000000` sur REQ, sans modification des adresses. CFG est
restitué à 1, les 16 IRQ restent correctes, BOOT est restauré puis relu
(`BOOT match=1`, session `853ccb3e951790ad685d67fb481b08cc`). L'activation
de l'horloge n'a donc pas rendu cette acquisition utilisable. Le code public
MT6763 place également ses fonctions get/release dans un bloc non compilé ;
le protocole générique MediaTek ne suffit pas à qualifier cette implémentation.

Le diagnostic suivant remplace ce chemin par une transaction dédiée au flux
vidéo hérité. Le [registre OVL_EN documenté pour MT6763](https://github.com/HelloVolla/android_kernel_volla_mt6763/blob/halium-9.0/drivers/misc/mediatek/video/mt6763/dispsys/ddp_reg_ovl.h)
possède un sélecteur de lecture des registres actifs au bit 20. Le BSP exige
EN=1, valide les adresses préparées et actives d'origine, puis écrit uniquement
les adresses des couches 0/3 vers le troisième tampon public déjà réservé.
Il vérifie leur prise en compte dans la banque active sur **deux fins d'image
fraîches et consécutives**, puis effectue le même parcours pour la restitution.
Une écriture partielle, un latch partagé sur deux images, une valeur étrangère,
un événement ancien/dupliqué, une erreur RDMA/SMI ou une lecture du sélecteur
incertaine ne libèrent pas les tampons. Une restitution incertaine conserve les
réservations et interdit tout dessin CPU avant le retour Fastboot indépendant.

Ce changement de contrat ne supprime pas une attente pour faire passer l'ancien
test : il remplace l'acquisition en échec par l'observation séparée des valeurs
préparées et actives. Aucune écriture de mutex, d'horloge, de reset, de bypass
shadow ou de force-commit n'est autorisée. La sélection de banque est restituée
après chaque lecture et les autres bits EN inattendus provoquent un refus.
Le diagnostic reste public, conserve tous les tampons et ne délivre pas encore
de jeton de retrait de lecteur privé ni d'autorisation de présentation.

L'automate possède au plus 96 octets, sans allocation ni attente interne. Le
pilote de diagnostic borne chaque transaction à 100 ms et huit observations,
avec la borne du compteur et le watchdog déjà présents. Il ne réserve aucun
nouveau framebuffer et garde huit traces dans le ring de 144 entrées. Une
divergence réelle entre adresses préparées et actives est exigée : un sélecteur
qui relit la même banque ne peut pas produire un succès. Le rapport
v3 distingue les adresses actives des anciens champs d'acquisition v1/v2 ; les
anciens rapports restent lisibles. Onze tests de modèle couvrent publication,
restitution et pertes d'acquittement. Le résultat matériel suivant clôt ce
protocole ; il ne doit pas être activé dans le système installé.

### Banque active indisponible et qualification de l'arrêt OVL

La session `28e87bae757e6d7737588b96ebb3a589`, image
`45b41d0a5d3a306ca56826604e4279fcfbb0dd279aeeecbca5e1af2cba7464d8`,
renvoie `0x54000000` : après écriture de `OVL_EN=0x100001`, sa relecture reste
`1`. Les adresses n'ont pas été modifiées. Le rapport conserve les huit traces,
les 16 IRQ réussies et la restitution des registres. La restauration BOOT a été
relue identique dans `post-display-update-20261110-37`, session
`24c426ce83f25018ae7661ba3cd5cdfc`. Le champ publié pour MT6763 n'est donc pas
utilisable sur ce bloc hérité ; il ne suffit pas de suivre le nom du SoC.

Le protocole v4 utilise désormais l'arrêt minimal du contrôleur exact. L'oracle
hôte exécute aussi `ovl_stop` (`0x5a36e8`) et `ovl_start` (`0x5a3224`) du
firmware sauvegardé : masque IRQ nul, EN bit 0 effacé, acquittement du statut ;
la reprise remet EN bit 0. La configuration DATAPATH déjà fonctionnelle reste
inchangée et le propriétaire IRQ existant conserve masque, route et polarité.
Les 40 cas de contrôle et 22 cas de format de l'oracle restent synthétiques,
sans accès USB ni liaison de code du firmware dans OGEN.

Avant toute adresse, EN doit être relu nul et le FSM inactif (`1` ou `2`) avec
les quatre bits RDMA-idle présents, sur deux observations distinctes du timer.
La transaction modifie uniquement les deux adresses publiques déjà réservées,
redémarre OVL et exige deux nouvelles fins de trame sans erreur. Elle restitue
ensuite les adresses d'origine par la même séquence. Une faute devient terminale
pour la transaction : un événement correct ultérieur ne peut pas la masquer.
Un arrêt non confirmé, avant toute adresse, autorise seulement la reprise de
l'image d'origine puis sa vérification par deux trames. Après une écriture
d'adresse incertaine, le même chemin d'arrêt est obligatoire pour la restitution.

Ce choix ajoute une interruption du flux OVL pendant ce diagnostic ; il ne
prétend pas être un page-flip fluide ni un gain de performances. Il évite les
champs shadow et mutex non fonctionnels sans les contourner par une fausse
réussite. DSI, clocks, resets et buffers privés restent hors périmètre. Le bail
conserve sa borne de 96 octets, aucune allocation ni attente interne ; le wrapper
de démarrage borne la transaction à 100 ms et le nombre d'observations. Les
huit traces v4 portent aussi les temps d'arrêt et de cycle complet, sans
agrandir le ring. Quatorze tests couvrent ces invariants et les écritures
partielles/pertes d'acquittement. Le résultat matériel ci-dessous qualifie ce
diagnostic public ; le Lab ne délivre toujours aucun jeton de retrait privé,
de mapping GPU→écran ou d'installation permanente sur cette seule base.

### Changement de tampon confirmé, puis raccordement GPU

Le 10 novembre, session `a4480bf8cb553d278402d9029592f56d`, image
`1fa51784cd3f0ace1225105b781ae7ad903c93d6c8d13abeb935a864a863a8cf`,
le rapport v4 donne `code=3`, `flags=1023`. Les deux passages observent
`FLOW=0x000f8c02`, deux échantillons inactifs puis deux IRQ de trame fraîches.
Les adresses d'origine et EN=1 sont restitués. Les arrêts prennent 56 et 40 ticks
à 13 MHz (4,3 et 3,1 µs) ; les transactions complètes prennent 411829 et
411864 ticks, y compris les deux trames. Ces valeurs ne mesurent ni le temps
de rendu, ni la cadence de l'UI, ni un vblank. Le rapport est conservé dans
la campagne de l'unité, opération `07f5537a2ece4780be0790c30d721ad1`, tentative
`fa6f7602cb75793a2883214485bb5c79`. BOOT est ensuite relu identique dans
`post-display-update-20261110-38`, session `0520e4949f1b57eb53044c1ae4f858b6`.

Le diagnostic distinct `gpu-scanout` relie maintenant le chemin DMA qualifié
au troisième tampon public hérité. La réservation existante de 4 096 000 octets
à `0x7f910000` est mappée à VA `0x400000`, sur exactement 1000 pages RW/NX.
Deux tables L3 ajoutent une réservation de 16 Kio à `0x48018000`, dont deux
pages de garde ; les 24 entrées finales restent invalides. Le propriétaire
vérifie les exclusions du firmware/noyau et la topologie d'écran avant d'y
accéder. Aucune allocation plein écran, aucun accès au coffre ni pointeur
fourni par une application ne sont ajoutés.

Le BSP ajoute ces 16 Kio à ses régions DMA CPU NC/XN. Une assertion de
compilation relie cette réservation et la sortie aux mappings effectivement
utilisés par le noyau. Elle évite de valider seulement les tables GPU alors que
leur accès CPU serait absent. Les tables partagent le bloc de traduction déjà
réservé au diagnostic DMA ; la capacité de tables CPU reste inchangée.

Après les lots DMA et petits rectangles, deux fragments remplissent chacun
une moitié 800 × 640 du tampon avec des couleurs distinctes. Le format commun
`Bgra8` rend l'ordre des octets explicite ; le clear reste RGBA dans le tile
buffer, avec un swizzle BGRA uniquement à l'écriture. Les 14 cas indépendants
du schéma v6 épinglé vérifient ce format, en plus des 14 cas RGBA existants.
Les références sont `pan_clear.c`, `pan_desc.c`, `pan_format.c` et `genxml/v6.xml`
du commit Mesa fixé dans `tools/gpu-shaders/compiler.lock.json`. Elles ne sont
pas liées à OGEN. La source originale reste conservée dans le cache d'outils.

Le CPU initialise les pixels à leur complément puis compare le million de
pixels, toutes les tables et les gardes **après** drain, retrait AS et arrêt L2.
Cette comparaison est une mesure de diagnostic, jamais une copie par frame
dans le compositeur. Le verrou MMU couvre une plage VA alignée de 8 Mio ; les
trous restent non mappés. Le lot réutilise l'encodeur, le cycle DMA et le contrôle
d'arrêt existants. Seule sa capacité explicite accepte cette étendue de drain.
Une erreur interdit le changement de tampon. Une incertitude DMA interdit aussi
le dessin du statut CPU jusqu'au redémarrage indépendant.

Le statut USB ne réécrit pas les pixels entre leur production et la transaction
OVL. Les adresses sont restituées avant de reprendre cet affichage. Douze traces
supplémentaires relient sortie GPU et résultat OVL ; le ring passe de 144 à
160 entrées (+384 octets de stockage, +1248 octets encodés, total console
12492 octets sous la limite USB inchangée de 16 Kio). Les modèles couvrent
chaque page, les limites, l'ordre BGRA, les écritures partielles, les corruptions,
les défauts préalables et l'interruption de chaque écriture du nouveau lot.
Le nouveau résultat peut qualifier cette liaison publique uniquement. Le
présentateur permanent, les surfaces privées et l'installation accélérée restent
des qualifications séparées ; ce diagnostic est refusé dans une image permanente.

Le raccordement public est confirmé sur la tablette le 10 novembre : session
`6f925133350789ffe91e537d9fce2609`, image
`51ecaba396227aecf1c9d528ba65598bfcea2fed36bd11675d49aaf55222e1ce`,
tentative `fddaa22325acb55ed01a7265ae8ac379`, opération
`10c139983202f3976526e7168ed939b5`. Le rapport donne `0x30f`, trois jobs
terminés, 1 024 000 pixels exacts, aucune erreur ni écart mémoire, puis OVL
v4 `code=3 / flags=1023`. Les tables, couleurs BGRA et limites sont relues
après retrait DMA ; les adresses d'affichage initiales, l'alimentation GPU et
sa consigne sont restituées. Le collecteur Recovery indépendant confirme
ensuite `BOOT match: 1` dans `post-gpu-scanout-20261110-39`, session
`c943871117dd804972a84e2253811a65`. Cela qualifie la liaison publique, sans
mesure de FPS ni activation du compositeur permanent.

### Propriétaire continu des sorties publiques

`port/src/scanout/stream.rs` étend la transaction OVL qualifiée sans ajouter
une autre file de surfaces : les baux viennent de `gen_graphics::FrameQueue`.
L'objet borné à 192 octets suit génération, époque, séquence, lecteur courant
et publication en cours. Il ne dessine, n'alloue, n'attend et ne configure aucune
IRQ. Ses appels `poll` font un pas borné ; au repos ils ne lisent aucun registre.
Le routeur doit armer des événements frais après publication. Deux événements
postérieurs distincts sont nécessaires ; l'absence d'événement expire via
l'échéance. `Accepted` demeure un retrait ordonné, sans horodatage physique.

La révocation avance l'époque avant le premier accès matériel, y compris en
cas d'échec de cet accès. Une sortie incertaine est conservée ; l'arrêt confirme
séparément la fin des lectures écran. Il ne prouve pas l'arrêt DMA du GPU et
n'autorise pas à omettre l'effacement privé. L'ancienne image ne peut pas
rallumer l'écran dans une nouvelle époque. Le retour aux adresses héritées est
réservé à l'atelier public et à sa fermeture, jamais à une récupération privée.

Le nouveau groupe `display-stream` reprend `gpu-scanout`, puis exerce les trois
surfaces publiques **60 fois**, avec arrêt/reprise dans une nouvelle époque au
milieu, arrêt final et restitution des adresses/IRQ initiales. Il réutilise les
pixels déjà produits ; il ne prétend pas qualifier un renderer GPU permanent.
Quatre enregistrements `360..363` restent dans les 160 entrées existantes ;
aucun framebuffer, mapping, registre ou budget d'image supplémentaire. Le Lab
exige le modèle de cycle de vie, le marqueur exact de cette image et les preuves
GPU/affichage du même rapport. Les images permanentes refusent ce marqueur.

Treize modèles hôte couvrent 1 000 rotations avec la file partagée, le parcours
natif de 60 rotations, les pertes d'acquittement avant/après chaque écriture,
les lectures de retour incohérentes, les délais sans IRQ, les événements tardifs,
la révocation aux différentes phases et la restitution. Ses temps de transaction incluent deux fins
de trame et ne sont ni des temps de rendu ni une mesure de FPS de l'OS.

Le groupe `display-stream-20261110-01` est confirmé sur l'unité : session
`eceab455189efba435d01a0b2b9bf96c`, essai `e40a34ba151319e5efa7aac319127484`.
Les 60 sélections, les trois sorties, l'arrêt/reprise et la restitution finale
sont confirmés (`code=3`). Les transactions occupent 411 802 à 411 859 ticks
à 13 MHz, soit environ 31,68 ms en incluant les deux observations de fin de trame.
Ce n'est pas un temps de rendu. Le lot GPU reste vérifié sur 1 024 000 pixels.
Le rapport automatique conserve 157 entrées. La restauration est relue avec
`BOOT match: 1` par `post-display-stream-20261110-40`, session
`f58aa6be731e135aefe1f49270dd75c2`.

### Commande GPU non bloquante

`port/src/gpu/job.rs` possède désormais une commande JM, bornée à 48 octets.
La préparation garde les têtes et registres déjà qualifiés, puis la publication
retient l'intention avant `START`. Une observation en attente lit trois registres ;
une complétion en lit sept, sans boucle, allocation ni attente. Les événements
GPU et CPU restent distincts : le propriétaire retire son ticket IRQ avant
l'acquittement du job. Seuls `DONE` frais, `NEXT/STATE` inactifs et une exception
nulle peuvent terminer la commande. Un échec reste terminal, y compris si une
écriture a été appliquée mais son acquittement perdu.

Le pilote de diagnostic réutilise cette même commande. Sa boucle d'amorçage
reste bornée à 100 000 pas ; un renderer permanent pourra la faire progresser
depuis ses échéances et interruptions. Une unique échéance de 500 ms couvre
maintenant fin GPU **et** réception CPU, au lieu de recommencer une attente
après `DONE`. L'initialisation alimentation/MMU et le drainage des caches restent
des protocoles séparés à raccorder hors du chemin de dessin. Une commande
terminée ne permet jamais à elle seule de lire ses pixels ou de les présenter.
Six modèles dédiés injectent erreurs, échéances, horloge inversée, bus disparu,
écriture ignorée et perte d'acquittement ; les 36 modèles DMA, shaders, tiler et
scanout utilisent aussi la nouvelle commande. La nouvelle version nécessite
sa propre vérification native avant d'être créditée du succès précédent.

Cette commande est maintenant vérifiée dans `display-stream-20261110-02`,
session `67c67f28430237b74d9a5571ee8f8a95`, image
`e1c5518abeb32ea7e7cc5542fefb54c114bb426d087ba4dc0b839c6e65089ac0`.
Le rapport USB `0f1f6c9645ccda1894da3cb5e5a8670a` confirme les lots DMA,
les 1 024 000 pixels et les 60 sélections (`0x30f / 3`), sans erreur.
Ce parcours emploie les jobs fragment fixes et la complétion observée par
registres ; il ne requalifie pas les shaders, les interruptions de jobs ou un
renderer permanent par transitivité. OGEN a été réécrit ; la relecture
indépendante `post-gpu-job-20261110-41`, session
`733920a8166dd9e5006c6b0bdd75984c`, confirme ensuite `BOOT match: 1`.

### Enchaînement et publication mémoire sans attente

`gpu/batch.rs` orchestre le plan existant de trois jobs avec le même `Job`.
Un appel prépare/démarre **un** job ou observe/retire son prédécesseur ; il ne
démarre jamais le suivant dans l'appel qui retire le précédent. Tous les
descripteurs sont validés avant la première publication. Un échec terminal
conserve les compteurs d'intention et de complétion, et la preuve de repos
séparée. Le propriétaire IRQ reste responsable de son ticket et de son annulation.
L'objet occupe au plus 160 octets (trois jobs et leur curseur, au lieu du
job local de 48 octets). Il n'alloue aucune surface ni file supplémentaire.

`gpu/cache.rs` sépare les étapes du drainage AS0 et du nettoyage L2. Chaque
appel fait au plus une lecture de statut et trois écritures, en plus du contrôle
borné des défauts par le propriétaire. Les trois étendues restent exactement
celles déjà qualifiées : commandes, raster et sortie publique. Aucun pointeur
fourni par une application, nouveau mapping ou pouvoir d'écriture MMIO n'est
introduit. L'objet est borné à 32 octets. Un ancien événement de nettoyage doit
être effacé et observé absent avant la nouvelle commande ; la complétion fraîche
doit ensuite être acquittée. Une écriture perdue, une erreur du bus ou une
horloge inversée rendent l'objet inutilisable. L'échéance de 500 ms porte sur
l'opération entière, sans se renouveler à chaque sous-étape.

Les diagnostics existants réutilisent ces deux propriétaires, avec leurs
boucles d'amorçage bornées conservées (100 000 observations par job et par
opération de cache, y compris si le compteur est figé). Un renderer peut appeler
leurs pas depuis l'ordonnanceur, sans attente dans dessin ou interruption.
Le nettoyage des caches ne prouve ni l'arrêt du lecteur écran ni l'effacement
des pixels privés. L'alimentation et la programmation initiale de l'AS restent
des opérations distinctes d'amorçage ; cette refactorisation ne constitue pas
encore un backend `RenderDevice` permanent.

Le contrôle Lab `gpu-submission-lifecycle` regroupe maintenant 15 modèles :
six pour un job, quatre pour les lots et cinq pour les caches. Les tests
existants de mémoire et DMA vérifient en plus l'ordre des registres, les
erreurs à chaque écriture et les pixels. Les nouvelles routines de lots/caches
doivent encore être vérifiées sur la tablette dans leur image propre.

L'image `display-stream-20261110-03` regroupe ces changements, session
`da366231dacce26c65914dcfee9f7d4b`, empreinte
`bcf2c259931e0ba2f1946984414b7c9ac1566e23c43029e666195a98a6586665`.
Ses 32 contrôles hors ligne passent, ainsi que 261 tests Rust du portage,
304 tests Python, `verify-core`, rustfmt et Clippy hôte/ARM64. L'essai matériel
`8af89cdd7713a116b324e2a5ba464d57` confirme ensuite les lots/caches, les
1 024 000 pixels exacts et 60 sélections des trois sorties. Les transactions
d'affichage prennent 411 804 à 411 860 ticks à 13 MHz, avec deux observations
de trame : ce ne sont pas des FPS. La remise en état électrique est confirmée.
La relecture `post-gpu-batch-20261111-42`, session
`1eddcdc25d130bef61c13afe302bdc0c`, confirme `BOOT match: 1` et la même image
OGEN. La source ayant évolué, ces preuves ne qualifient pas le candidat suivant.

### Images renouvelées dans un espace GPU persistant

Le test groupé `display-stream-public-v2` raccorde maintenant `gpu/live::Session`,
`gpu/frame::Frame` et `scanout::stream::Stream` à la file d'images partagée.
L'AS, les shaders matériels et le L2 sont ouverts une fois ; les tables restent
immuables pendant les images suivantes. Seule la page de commandes de 4 Kio
est republiée entre deux images terminées. Un `Published` non copiable ne sort
du propriétaire qu'après les trois jobs, le drainage de l'AS et un nettoyage L2
frais et acquitté. Le présentateur consomme cette preuve et vérifie encore
génération, époque et exclusion du tampon affiché. Les erreurs retiennent les
ressources ; un arrêt GPU incertain interdit de rétablir les anciennes adresses
d'écran ou de couper son alimentation.

Les sorties restent les trois tampons hérités, soit **aucun framebuffer ajouté**.
Les six pages L3 et deux gardes occupent **32 Kio** à `0x48018000`, au lieu des
16 Kio du test d'une seule sortie. Les deux propriétaires se succèdent après
retrait de l'AS précédent ; ils ne s'additionnent pas. Cette zone s'arrête avant
le code à `0x48020000`. La composition ARM64 vérifie sa réservation et son
mapping CPU NC/XN. Chaque sortie possède 1 000 feuilles RW/NX et 24 entrées
invalides ; les fenêtres VA sont `0x400000`, `0x800000`, `0xc00000`.
Le verrou de drainage couvre les 16 Mio alignés : l'encodage est
`log2(taille)-1 = 23`, suivant le
[protocole AS de Panfrost](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/panfrost/panfrost_mmu.c).
Les applications n'obtiennent aucun accès à ces adresses.

Le diagnostic produit 60 paires de couleurs différentes, réparties sur les trois
sorties. Il compare entièrement les trois premières et trois dernières images,
et douze pixels par image intermédiaire : **6 144 648 pixels vérifiés** et
180 jobs attendus. Il interrompt l'affichage à mi-parcours, change d'époque et
reprend sans recréer l'AS. Sept entrées versionnées tiennent dans le rapport
existant de 160 entrées. Le temps rendu/caches et le temps de transaction écran
restent séparés. Le Lab continue à lire v1, mais n'attribue jamais ses preuves de
sélection statique à ce nouveau moteur.

Les pas réutilisables n'attendent pas et n'allouent pas. `Frame` est borné à
256 octets ; le propriétaire d'écran reste borné à 192 octets. L'ouverture et
la fermeture de l'AS sont encore des opérations de service/amorcage ; la boucle
de qualification est bornée et distincte de la cadence UI. Les tests injectent
la perte d'acquittement avant/après chacune des 31 écritures par image, les
délais de cache, l'horloge inversée, la révocation en vol et les mappings étrangers.
Le parcours v2 reste public et expérimental : il ne qualifie pas encore le
rendu de scènes OGEN, l'effacement des surfaces privées, la récupération en
production, la recharge native ni une installation permanente accélérée.

L'essai matériel `d7c4f2e75e919472e9d5a09a29ed8055` de la session
`232220a3693fc8460d200b21a67faeae` confirme ces 60 images renouvelées,
180 jobs et 6 144 648 pixels comparés, avec une seule activation de l'AS.
Les trois sorties, l'interruption/reprise et la remise en état électrique sont
confirmées. Le rendu/nettoyage prend 12 178 à 12 858 ticks à 13 MHz pour ces
motifs simples ; cette mesure ne représente pas le coût d'une scène OGEN.
La relecture `post-live-stream-20261111-43`, session
`e6a3f1ad05f9b80147861ede1ccb0f2e`, confirme `BOOT match: 1` après restauration.
Les preuves sont conservées dans `state/devices/mt6763-tablet/gpu/live-stream-20261111-01/`
et le dossier de relecture correspondant. Aucun nouvel essai isolé de cette
chaîne n'est nécessaire sans modification qui invalide sa preuve.

### Raccordement des scènes OGEN au moteur natif

Les vues fournissent `SceneFrame` au compositeur partagé. Le portage encode
ces scènes pour le G71 et conserve les particularités du matériel dans le BSP.

- `gpu/scene.rs` valide la scène complète et emprunte son catalogue, son atlas et
  ses commandes. Il refuse les alias lecture/écriture, époques étrangères,
  débordements et pixels d'une autre époque. Il chiffre la demande avant
  de remplir les instances dans la mémoire de l'appelant, sans allocation ni
  publication d'un préfixe partiel. Les lots commencent à un multiple de 64 octets.
- `gpu/bifrost/vertex.rs` encode les jobs de sommets communs au diagnostic déjà
  qualifié et au futur renderer, avec les deux UBO natifs et les sorties bornées.
  Les huit tailles de lots sont comparées indépendamment au XML v6 de Mesa.
- `gpu/programs.rs` prépare les sept programmes système issus du compilateur
  fixé : sommets, géométrie, textures, couches, arrière-plan, verre et flou.
  Le mapping de code demande 12 Kio, dont 9 088 octets utilisés avec alignement.
  Les états de fusion distinguent alpha droit, couches prémultipliées et
  remplacement opaque. Le Lab contrôle code, provenance, bindings et états avec
  le XML v6 ; aucun compilateur ou shader applicatif n'entre dans le noyau.

Le test `gpu_scene` parcourt 72 scènes réellement produites par `gen_ui` dans
Maximum, Équilibré et Low : accueil, widgets, apps, recherche, contrôles,
récents, paramètres et extinction. Les scènes atteignent 73 lots, 10 passes
et 526 instances. Les tests hôte refusent une erreur tardive, un atlas invalide
et un changement d'époque pendant le rendu.

#### Encodage des passes et exécution

`scene/assets.rs` prépare le fond XRGB, l'atlas de couverture R8 et le logo
RGBA dans l'ordre des lignes attendu par les shaders communs. Les passes qui
produisent une texture utilisent la même orientation. La projection de la
sortie garde l'ordre de la dalle et son format BGRA. Les quatre formats et
l'enchaînement de deux dessins sont comparés aux descripteurs v6 de Mesa.

`scene/layout.rs` calcule un seul espace d'adressage à partir d'une réservation
explicite. Le code est RX. Les entrées et images importées sont en lecture seule
et non exécutables. Les tables et trous sont hors des feuilles accessibles au
GPU. Les trois sorties réutilisent les tampons hérités. La configuration
d'essai de 64 passes, avec un tas de tuilage de 4 Mio, demande 42 164 224 octets
de RAM dédiée, dont 122 880 pour les tables. Ce budget est calculé et testé sur
l'hôte. La capacité du tas et la réservation effective restent à confirmer
dans l'image native.

`scene/packets.rs` encode tous les descripteurs avant publication. Une passe
avec dessins soumet une chaîne de sommets et de tuilage, puis un job de
fragments. Un effacement seul utilise le job de fragments. Les dépendances
préservent l'ordre des dessins. `scene/run.rs` réutilise `Frame` et les opérations
de cache du pilote. Il partage le tas et les sorties de sommets entre les
passes après leur retrait, avec une échéance de 500 ms pour la scène entière.
Le bit de chaîne alterne par slot, suivant les [registres Job Manager décrits
dans Panfrost](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/panfrost/panfrost_regs.h).
Les 72 scènes encodées sans allocation atteignent 76 544 octets de commandes,
47 536 octets d'entrées et 290 880 octets de positions et attributs simultanés.
Le compte de jobs et ces tailles ne mesurent pas la cadence sur la tablette.

Le modèle vérifie l'acceptation après le dernier rendu et le retrait du
lecteur précédent. Une scène révoquée en vol termine sa passe, renonce aux
suivantes et rend son bail avec `Discarded`. Device Lab regroupe ces contrôles
avec ceux du flux public sous `display-stream-lifecycle`.

#### Compositeur dans le noyau de développement

`scene/device.rs` implémente `RenderDevice` et `Presenter`. Le BSP l'expose
par `DisplayDevice::graphics` dans l'image `--native-scene`. Le boot valide
la réservation LK et ses conflits avec le DTB actif, puis prépare et relit
les tables AS0. La fenêtre NC/XN réservée fait 42 164 224 octets. Les commandes
et les instances sont préparées directement dans cette fenêtre. Les trois
sorties héritées et la file du compositeur restent les seuls propriétaires
des baux d'affichage. Le stockage des 64 descripteurs de passe est borné.

La présentation attend une fin GPU, le drainage de l'AS, un nettoyage et
deux observations OVL0 fraîches. Le pilote d'affichage conserve son IRQ
pendant toute la session. Le GPU vérifie l'état des jobs par pas cadencés
durant le travail. Une échéance de présentation indépendante permet de
progresser même quand l'interface est au repos. Les deux modes partagent
le même minuteur, qui cesse les réveils supplémentaires à la fin des travaux.

Un changement d'époque rend le panneau sombre et retire la passe en cours
et les lecteurs d'écran. L'effacement s'effectue par tranches de 256 Kio
et couvre les descripteurs, les instances, les surfaces retenues, le
tas de tuilage et les sorties. Les textures système immuables restent
disponibles. En cas de perte certaine de capacité, le repli révoque AS0 et
rétablit les adresses héritées après effacement. Une fin DMA incertaine
maintient la réservation et coupe la présentation.

`port.py package-core-preview --native-scene` construit l'image ARM64
sans volume système. La dalle fixe sélectionne l'atlas et le logo à la
compilation à partir du même calcul de viewport que le noyau. Cela retire
les autres densités du binaire et garde les pixels de la densité utilisée.
`lab_check.py --native-scene` vérifie ses sources,
les protocoles d'origine, les modèles et son entrée CPU/DTB en EL1 et EL2.
L'image sans transport reste réservée à cette validation hors ligne. Le mode
`owned-probe --kind native-scene --usb-results` déclare une campagne physique
séparée des anciens diagnostics GPU. Il utilise les mêmes admissions, le
journal de retour OGEN et le secours indépendant. Il n'ouvre aucun volume.

La campagne commune `devices/lab-agent/src/scene.rs` décrit 72 cas : trois
profils, huit vues et trois instants par transition. L'adaptateur emploie le
vrai `SceneRenderer`, les atlas du panneau et le compositeur natif. Trois
révocations sont déclenchées avec une image en cours ; aucune complétion
obsolète ne doit être présentée. Les compteurs avancent après acceptation OVL,
pas à la soumission. Le dernier service retire shaders, tiler, AS0 et L2,
efface les surfaces, restaure OVL et son IRQ, puis ferme le domaine et rétablit
le rail. La fermeture électrique progresse désormais par pas sans attente,
dans le même propriétaire de récupération, avant d'autoriser le repli CPU.
Les séquences conservent l'ordre des opérations d'origine ; cette version
différée doit encore être vérifiée sur matériel séparément du premier succès.

Le rapport numérique est figé après cette fermeture puis exporté par le
transport USB existant, lié à la session. L'export reste possible en cas
d'échec avec les pixels incertains en quarantaine. Le mode `--short-usb` borne
le démarrage complet à 20 secondes, dont au plus 12 pour les scènes et 3 pour
la récupération ; le mode ordinaire garde 45 secondes et 32 pour les scènes.
Un délai dépassé ou un parcours incomplet ne crédite jamais la qualification.
Les modes courts n'altèrent ni les profils ni les pixels demandés.

Le premier essai matériel de cette campagne a renvoyé un délai dépassé avant
la première présentation. Il a révélé que le délai de retrait OVL commençait
avant le téléversement des ressources froides. L'état `Loading` conserve
désormais les lecteurs hérités et diffère ce retrait jusqu'à la fin des
téléversements. Une révocation pendant le chargement conserve l'époque en
attente sans consommer de délai matériel. Le modèle couvre un chargement bien
plus long que ce délai et le changement d'époque pendant celui-ci.

Ces capacités du code ne valent pas qualification permanente. Les scènes
sur matériel, l'énergie, le verrouillage/réveil prolongé, la recharge native
et les admissions d'installation restent des preuves séparées.
`accelerated_ready` reste faux jusqu'à leur validation.

#### Campagne de scènes validée sur la tablette

La session `969438bf9d47b76ed56f7e0a06806998` a passé les 72 présentations, les trois profils, trois révocations en cours de travail, le retrait des surfaces, la restitution OVL/IRQ et la fermeture du domaine/rail. Le rapport USB immuable et l'observation visuelle sont dans `state/devices/mt6763-tablet/gpu/native-scene-20261111-05/`. L'opérateur a confirmé le défilement des écrans OGEN. Le parcours mesure 3 822 604 µs, avec un cas maximal de 110 918 µs et 35 783 µs cumulées d'encodage. Ces durées comprennent des charges différentes et des révocations ; elles ne mesurent pas des FPS ni un gain par rapport au rendu CPU.

Un deuxième défaut du banc d'essai a été corrigé avant ce succès : la génération du périphérique et son époque de sécurité sont deux identités différentes. La campagne déclare maintenant l'époque 1 via `Compositor::invalidate` avant les ressources froides. Le test vérifie le rejet d'une époque non établie, puis la présentation correcte après déclaration. Les 72 scènes sont aussi encodées hors ligne avec les vraies étiquettes privées et le budget exact du BSP.

Le mode système utilise un marqueur distinct, `OGEN_NATIVE_SYSTEM_COMPOSITOR_V1`. Il est limité à la variante standalone possédant déjà son volume, sans autorité d'enrôlement, de diagnostic ni d'export USB. Il conserve le tactile, les services et le moteur d'interface habituels. `prepare-update --graphics native` construit et vérifie cette image hors ligne en réutilisant l'identité du volume existant. La préparation ne modifie pas la tablette et n'accorde pas l'admission permanente. Recharge native, protections, cycle d'alimentation, secours autonome et essai prolongé restent à qualifier pour cette image système.

#### Restitution électrique sans attente active

`power::Retirement` consomme le bail G71 complet après retrait des jobs, caches
et AS. Chaque appel fait au plus une lecture et une écriture ; il conserve les
acquittements SRAM, les protections AXI et les deux banques SPM. Une opération
expire après 20 ms ou 4 096 appels sans progrès. Une erreur reste terminale,
sans relecture permissive, remise sous tension ou rejeu de commande.

Le rail utilise ensuite des transactions WACS2 privées différées, bornées à
une observation et une commande par appel. Identité, préimage, écriture du seul
bit autorisé, relecture et état réel désactivé précèdent le résultat de succès.
Le propriétaire électrique est limité à 48 octets et celui du rail à 128,
sans tas ni surface supplémentaire. Les descriptions d'opérations résident
en lecture seule. Le BSP conserve un bail exclusif du canal PMIC pendant les
transactions différées ; horloge, batterie et touche d'alimentation diffèrent
leurs mesures. Une réponse incertaine ne peut pas être consommée par un autre
service. Le bail reste en quarantaine en cas d'échec de transaction.

Les modèles comparent la trace différée à la fermeture froide existante,
injectent une panne à chaque écriture, figent/inversent le compteur et font
perdre les acquittements SPM/PMIC. Le compositeur refuse le repli CPU si cette
dernière phase échoue. Ces modèles ne prouvent ni une recharge native, ni une
cadence, ni une fermeture électrique physique de la nouvelle image.

La fermeture différée a ensuite réussi sur matériel dans
`native-scene-20261111-06`, session `3db5c2bb1d5bdad1f4fb5fb1059ff9d3` :
72 images acceptées, les trois profils, trois révocations en cours de travail,
retrait des surfaces et restitution du domaine/rail confirmés. Le rapport brut
`71bf2b6680e15202aef85ac29b3feef4-usb-report.json` est conservé dans ce dossier.
La relecture Recovery `post-native-scene-20261111-47` confirme ensuite les
968 704 octets et l'empreinte de l'image OGEN réservée. Cette réussite remplace
le besoin de rejouer cette même campagne ; le système complet doit encore
qualifier ses parcours d'alimentation, de secours et d'utilisation prolongée.

#### Système complet et clignotement de la sortie

Le parcours `runtime-trial-20261111-06`, session
`c1f9dbebef4aa0dff57b7c28a41fef7d`, a confirmé 40 images acceptées,
veille/réveil et huit secondes de recharge sans interface après l'arrêt.
Les quatre fenêtres contiennent 37 mesures et deux réarmements du watchdog.
Les courants moyens sont −295 900 µA à l'écran allumé, +198 355 µA en veille,
−312 543 µA au réveil et +197 814 µA en mode charge. Le bilan fonctionnel du
rapport ne constitue donc pas une preuve de recharge nette écran allumé.
L'opérateur a signalé un bref clignotement de **tout l'écran** pendant l'UI.
L'affichage continu ne doit pas être déclaré stabilisé sur ce seul bilan.

Le chemin v4 arrêt/inactivité/adresses/reprise restait réparti sur plusieurs
passages du scheduler, même lorsque l'inactivité était déjà vérifiable. Le
compositeur de cette carte prend maintenant au plus deux observations séparées
du compteur et des registres dans le même passage, immédiatement après la fin
GPU. Il reprend OVL dès que le contrat existant le permet. Aucune attente
active, section critique, écriture de mutex ou réduction de qualité n'est
ajoutée. Si le compteur ou les lecteurs n'avancent pas, il rend la main avec
les mêmes échéances et les tampons réservés. Deux fins de trame fraîches restent
obligatoires avant toute libération ; révocation et effacement restent séparés.

Les nouveaux modèles couvrent seize changements immédiats, l'absence d'IRQ,
le compteur figé, le contrôleur retardé, les fautes tardives et la révocation.
Un résumé de 32 octets et son début d'intervalle optionnel de 16 octets sont
les seules données ajoutées au propriétaire. Le Lab exporte deux traces
`4d3`/`4d4` : nombre/somme et minimum/maximum, en ticks à 13 MHz, de la demande
de changement jusqu'à la reprise OVL confirmée. Cet intervalle comprend les
contrôles et l'ordonnancement ; il ne mesure ni le noir de la dalle ni les FPS.
Les retraits pour effacement/restauration ne sont pas comptés. Aucun tampon,
plan ou pixel n'est ajouté ou modifié par cette optimisation.

L'image et le rapport antérieurs restent conservés dans leur session. Cette
correction exige une nouvelle observation visuelle et ses mesures matérielles ;
son succès sur modèle ne suffit pas à affirmer que le clignotement est résolu.

Le parcours runtime07 a ensuite confirmé 35 images acceptées et les quatre
fenêtres d'alimentation. L'intervalle demande/reprise OVL varie de 10,846 à
15 468,769 µs, avec une moyenne de 8 812,703 µs. Ces valeurs ne sont pas la durée
du noir de dalle. L'opérateur n'a pas pu observer cet essai : la stabilité
visuelle reste donc à confirmer. Le rapport brut et sa relecture référence59
restent liés à cette session dans `state/devices/mt6763-tablet/`.

#### Présentation continue et diagnostic du système complet

L'essai `release-qualification-20261111-01` n'est **pas qualifié** : la tablette
est revenue dans Recovery sans rapport USB final, et l'opérateur a vu des
clignotements. Le lecteur `retained-ogen` n'a retrouvé aucune trace portant le
nonce de cet essai ; ses zéros indiquent des données absentes, pas un succès.
L'image BOOT réservée et le réglage USB ont ensuite été restaurés, en restant
en Fastboot. La cause exacte de l'arrêt ne peut pas être déduite de ces zéros.

Le compositeur utilise maintenant `Stream::new_live`. Les mises à jour ordinaires
écrivent seulement les adresses des deux couches déjà validées ; OVL reste
activé. La couche 0 change avant la couche 3 opaque qui la recouvre. Les deux
surfaces sont complètes et publiées avant l'écriture. Tous les anciens lecteurs
restent réservés jusqu'à **deux EOF fraîchement armés après publication**, sans
transformer une relecture d'adresse en lecture de banque active ou en vblank.
Le contrat vidéo laisse une trame pour la prise en compte à SOF puis une trame
complète pour le retrait. Ce contrat reste soumis à la qualification physique
de cette carte ; un modèle ne démontre pas la stabilité de la dalle.

Cette opération d'adresse est distincte de `stop/idle/adresses/reprise`, conservée
pour révocation, effacement, restitution et sortie d'erreur. Une écriture perdue
ou partielle retient tous les tampons jusqu'à cet arrêt confirmé. Aucun filtre,
profil, pixel, tampon, mutex, registre shadow ou programmation d'IRQ n'est ajouté.
L'oracle `scanout_live_check.py` exécute douze cas du chemin CPU non-CMDQ exact
d'`ovl_layer_config` du noyau sauvegardé : une écriture ADDR et DSB, sans écriture
EN. Le [pilote MT6763 publié](https://github.com/HelloVolla/android_kernel_volla_mt6763/blob/halium-9.0/drivers/misc/mediatek/video/mt6763/dispsys/ddp_ovl.c)
documente également cette écriture. L'oracle ne qualifie ni la latence du latch
matériel ni l'affichage. Les modèles conservent le chemin précédent et ajoutent
1 000 changements continus, les pertes d'écriture/EOF, la révocation et le vrai
compositeur jusqu'au retrait complet. La capacité de Stream reste 192 octets.
Deux compteurs BSP atomiques ajoutent 16 octets : écritures d'adresses et demandes
d'arrêt émises, exportées uniquement comme nombres publics en trace `4f3`.
Ils ne mesurent pas des FPS ni des clignotements physiques.

Le noyau conserve désormais l'échec initial d'une campagne pendant sa fermeture
normale par UI/service, au lieu d'abandonner cette pile pour exporter. Une entrée
terminale en mode charge prouve la fermeture et le retrait du service ; les
drains GPU/chargeur restent obligatoires avant le rapport. Une faute de maintenance
dans cette phase peut donc exporter un **résultat négatif**. Sans cette frontière,
le rapport reste interdit et le secours indépendant reprend la main. Les délais,
bornes électriques, durées d'observation et règles d'admission ne sont pas relevés.
QEMU exerce aussi un réveil externe prématuré : l'échec reste présent, puis les
vrais propriétaires UI/service ferment le système avant le diagnostic terminal.

## Comparaison des pixels pendant les transitions — 12 novembre 2026

La vidéo du système permanent GPU15 montre des textes incomplets, des vues
partiellement effacées et des superpositions pendant les transitions, alors que
les vues au repos redeviennent lisibles. Le résultat interactif est négatif.
Les preuves de recharge, de veille/reprise et de secours restent distinctes de
la conformité graphique ; les compter comme validation des gestes était
insuffisant. La cause du défaut n'est pas encore établie.

La campagne publique `native-scene` compare maintenant les pixels de 16 images
avant les 72 échantillons de scènes existants. Elle exerce le même compositeur :

- 1, 2, 17 puis 256 rectangles, en rendu direct, en texture conservée, puis en
  16 régions découpées et déplacées ; 256 points de couleur connus par image ;
- huit lignes de texte public, en rendu direct, conservé, découpé puis déplacé ;
  512 points comparés au direct, qui doit lui-même contenir du premier plan.

La tolérance RGB est de 1 unité, l'alpha de présentation n'étant pas contractuel.
Les erreurs sont conservées sans interrompre les autres comparaisons. Le rapport
sépare `scene_campaign_verified` de `pixel_conformance_verified` et ne déduit ni
FPS, ni stabilité de dalle, ni qualité des gestes de ces seuls résultats.
Les traces `500..50f` donnent comptes, amplitude et premier écart ; `530..532`
lient la version, la fin du parcours et la référence de texte non vide.

La lecture est compilée uniquement avec `lab-pixel-readback` dans le diagnostic
public sans stockage. Le mode permanent et les essais ouvrant le volume sont
exclus. Le token accepté, l'époque, l'absence de travail en vol et les bornes du
tampon sont vérifiés avant au plus 512 lectures alignées. Le scratch local est
de 8 Kio pour la comparaison et 4 Kio pour les offsets ARM64, dans la pile
existante de 1 Mio ; aucun tampon plein écran ni capacité de production n'est
ajouté. La campagne réutilise les délais existants de 12/32 secondes et les
arrêts de 20/45 secondes. Les gestes privés de la vidéo ne sont pas rejoués.

Le candidat court `interactive-pixels-20261112-03` a été exécuté : les douze
comparaisons de rectangles sont exactes. Le texte conservé en plein écran
présente 96 écarts sur 512 points, d'amplitude maximale 25 ; les deux variantes
découpées présentent chacune un écart d'amplitude 2. Les 72 scènes UI terminent
leur parcours, mais la conformité des pixels échoue. Ces différences ne
suffisent pas encore à expliquer les disparitions observées pendant les gestes.
La capture brute est conservée avec l'essai
`e42da5c1b49268364cb684935fa72258` ; GPU15 a été restauré et relu.

La version 2 du diagnostic conserve ces seize cas et ajoute dix-huit images :
réutilisation du texte conservé, 128 cellules publiques mélangeant rectangles
et glyphes, changement de leurs couleurs/textes, et quatre positions de gestes
de l'UI réelle comparées avec cache froid puis chaud. Les variantes groupées
et entrelacées doivent dessiner la même image ; leurs cellules disjointes et
leurs points de couleur connus sont vérifiés indépendamment. Les traces
`533..534` vérifient que les références contiennent aussi du texte. Le rapport
doit recevoir les 34 cas avant de conclure ; ni les 106 présentations attendues
ni un compteur GPU sans erreur ne remplacent cette comparaison.

Le candidat `05` a échoué avant son rapport : sa chaîne d'entrée ARM64 réservait
1 081 152 octets dans la pile de 1 Mio. Le diagnostic emprunte désormais les
propriétaires UI existants, sans augmenter la pile. Le candidat `06` a transmis
les 34 comparaisons et terminé les 72 scènes UI. Les cellules groupées en deux
lots vérifient leurs couleurs et leur texte ; les mêmes cellules entrelacées
en 256 lots présentent 502 écarts sur 512 points, d'amplitude maximale 239.
Les variantes conservées présentent 511 à 512 écarts, et les quatre positions
de gestes réels 494 à 509 écarts entre cache froid et chaud. La capture brute
est liée à l'essai `53874e1fe7f4e0c28308cd81741b0b9f`. GPU15 a été restauré ;
la conformité graphique demeure négative et la cause exacte reste à établir.

Le candidat `07` conserve ce parcours et ajoute la lecture de huit lots publics
après acceptation de leur image : état des jobs vertex/tiler, premier et dernier
sommet transformés, première variable interpolée et coordonnées d'entrée. Les
lots choisis incluent les deux lots groupés, les quatre premiers et les deux
derniers lots entrelacés. Les adresses sont relues depuis les descripteurs GPU
et bornées dans leurs réservations ; seuls les résultats de la dernière passe
sont admissibles, car les précédentes réutilisent l'arène. Les traces `538..539`
et `540..567` lient ces huit relevés ; `570..573` conservent seize pixels publics.
Le total reste inférieur à la capacité existante de 192 enregistrements.

Cette lecture reste exclue du mode permanent et des essais ouvrant le volume.
Les tests rejettent les tokens non acceptés, périmés, révoqués et les indices
hors limites. Le rapport distingue la complétude des traces, la fin des jobs
et la conformité des pixels. Le candidat `07`, essai
`44536ef491afb15d48d3c51d0878a8a9`, a reçu ses 135 traces : les huit paires de
jobs observées sont terminées, leurs premiers/derniers sommets ont les positions
attendues et leur première variable locale vaut `(0, 0, 0, 1)`. Les mêmes erreurs
de pixels persistent. Parmi les seize premiers points entrelacés, le rectangle
de la première cellule apparaît sans ses lettres, puis les trois cellules
suivantes restent à la couleur du fond. Ces observations ne prouvent pas que
les autres variables interpolées sont correctes.

Le candidat `08` ajoute les huit vecteurs de quatre composantes du premier
sommet pour quatre lots : rectangle/texte groupés et texte/puis rectangle
entrelacés. Les traces `578..579` et `580..5a3` conservent les 128 mots bruts,
avec leurs identités ; les valeurs non finies restent visibles dans le rapport.
Les 38 enregistrements supplémentaires portent le total attendu à 173 dans
la capacité existante de 192. Aucune mémoire de production n'est ouverte.
Ses tests de portée, de rapport incomplet et ses 31 contrôles d'image passent.
L'essai `27695f9b4a746160b066d67fdf65adbd` a reçu les 173 traces. Les huit
vecteurs du premier sommet du texte groupé et entrelacé sont identiques bit à
bit ; le rectangle entrelacé invisible possède les limites, couleurs et clip
attendus. Les 34 comparaisons et 72 scènes se terminent, mais les erreurs de
pixels persistent. Cela ne vérifie pas tous les autres sommets et ne prouve
pas encore la cause. GPU15 a été restauré et relu dans la session
`fc7e29eed39568fc5c9bf1873148a8ed`. Aucun correctif de production n'est validé.

Le diagnostic `09` conserve ces 34 comparaisons et ajoute deux images aux
mêmes géométries groupées/entrelacées. Seuls les états de fragment sont remplacés
par le programme magenta constant déjà qualifié : aucun accès aux variables
interpolées, textures ou uniformes, mélange opaque. Les sommets, descripteurs
de dessin et dépendances restent ceux du chemin normal. Chaque image est
comparée à 384 points magenta et 128 points de fond indépendants ; un remplissage
accidentel de tout l'écran échoue aussi. Les traces `5b0..5b1` attestent l'entrée
et la sortie du mode, les cas `34..35` portent les écarts. La version 3 attend
36 comparaisons, 108 images acceptées et 177 traces, sans agrandir le journal.

Ce mode n'existe que sous `lab-pixel-readback`. Son activation requiert une
image acceptée, aucune opération en vol et une lecture autorisée par le
transport du boot public sans stockage. Une révocation l'efface. Le programme
utilise 192 octets de la capacité RX existante de 12 Kio ; les builds permanents
conservent ces octets à zéro. Aucun shader d'application ni sélection de mode
depuis l'UI n'est introduit. La réussite de ces deux cas ne peut pas masquer
un échec des 34 comparaisons normales.

L'essai `f4ec67b80a05dc9ff46cdadeea656beb` de `09` a reçu ses 177 traces.
La mire magenta groupée est exacte sur les 512 points ; la même mire entrelacée
diffère sur 361 points, dont le premier vaut le fond à la place d'une forme.
Le défaut subsiste donc sans lecture de texture ni variable interpolée par le
fragment. Cela ne démontre pas la validité de tous les sommets ni une cause
matérielle précise. GPU15 est restauré et la relecture
`8e74ace74dc990461e0bb1d2db69d8ae` est enregistrée.

Le diagnostic `10` conserve tous ces cas et ajoute trois paires groupée/entrelacée
magenta : dépendance du job de sommets au tiler précédent, prélecture autorisée
dans les en-têtes des jobs, puis ces deux interventions ensemble. Les champs
de géométrie, le nombre de dessins, les dépendances obligatoires des tilers et
les régions mémoire sont conservés. Le test hôte suit les vrais liens des
paquets et vérifie que seuls ces champs d'en-tête changent. Il couvre aussi
le refus hors portée publique, pendant un job et après révocation.

La version 4 attend 42 comparaisons, 114 images acceptées et 188 traces ; les
cas `36..41` et les marqueurs `5b2..5b6` identifient les trois combinaisons.
Le scratch, les surfaces et la capacité du journal restent inchangés ; seul
un sélecteur compilé dans la portée de laboratoire est ajouté au propriétaire
du périphérique. Aucune allocation ni attente n'est introduite dans le rendu.
Le mode est remis à zéro avant la suite de la campagne et lors de l'effacement.
Il sert à isoler une cause : aucun gain de performance ni correctif permanent
n'est déduit de sa compilation, et les échecs antérieurs restent visibles.

Le diagnostic `10`, essai `daa3962c04f858b956bf53c85f5bfdb2`, reçoit bien
188 traces : les trois interventions laissent exactement 361/512 erreurs
sur chaque mire magenta entrelacée, contre zéro sur chaque mire groupée.
Les 114 images sont acceptées, sans que cela établisse leur conformité.
GPU15 est restauré ; la relecture `d02e1028b2e017ec61284116a8838405` est
enregistrée. Ces réglages ne constituent pas un correctif.

Le diagnostic `11` remplace ces trois paires négatives et les anciens relevés
détaillés du seul premier sommet par un audit de **tous les 1 536 sommets**
des deux mires magenta. Il suit les liens réels des 2/256 lots, lit les bornes
des 384 instances et compare chaque coin aux coordonnées écran attendues.
La tolérance XY est de 1/256 pixel (SNAP4), Z/W sont exacts ; le premier
sommet incorrect, ses bits, ses bornes, le nombre d'erreurs et les valeurs
non finies restent visibles. Les coordonnées d'entrée ne sont pas une preuve
indépendante de validité de la scène ; les 512 échantillons RGB gardent leur
oracle séparé. Leur carte de réussite complète localise les dessins manquants.

Les deux contextes du tiler et leurs descripteurs de tas sont également relevés
après retraite. Cet accès exige le jeton exact, aucun travail en vol et la
portée publique sans stockage. Liens, alignements et plages sont validés avant
chaque lecture ; 256 lots et 1 536 sommets bornent ce parcours linéaire. Aucun
accès mémoire général ni capture privée n'est ajouté. La version 5 conserve
les 36 comparaisons initiales, 108 images acceptées et attend 185 traces dans
les 192 emplacements existants. Le rapport ancien reste lisible ; un relevé
incomplet ou contradictoire ne devient jamais une qualification positive.
Ce travail ne modifie aucun chemin de rendu de production et n'alloue aucune
surface supplémentaire.

L'essai `1b1e88e57afcc9456a4b7c4609f9d373` de `11` reçoit ses 185 traces et
108 images acceptées. Les 1 536 positions de chacune des deux mires sont
correctes dans la tolérance annoncée, sans valeur non finie ni statut de job
incorrect. La mire entrelacée conserve pourtant 361/512 échantillons erronés.
Le tas utilise respectivement 182 528 et 122 112 octets sur les 4 Mio réservés :
ce relevé ne justifie pas de l'agrandir. La lecture des positions après retraite
ne prouve pas leur visibilité au tiler pendant son exécution. GPU15 est
restauré ; la relecture `e5da720a94dd78d447b056042991c41a` est enregistrée.

Le diagnostic `12` conserve les 36 comparaisons de référence et remplace
l'audit déjà recueilli des sommets/tas par trois interventions croisées :
`JOB_HEADER.invalidate_cache` sur les tilers, tests de fragments différés sans
élimination anticipée de pixels, puis les deux. Chaque intervention dessine
la même scène groupée et entrelacée, d'abord en magenta puis avec les shaders
ordinaires de formes et de texte. Le second contrôle vérifie les couleurs
connues et une présence minimale de texte avant de comparer les deux ordres.
Les descriptions v6 et `pan_earlyzs.c` du Mesa épinglé définissent les champs ;
elles ne prouvent pas que l'un d'eux est la cause de ce défaut matériel.

La version 6 comprend 48 comparaisons, 120 images acceptées attendues et
159 traces dans les 192 emplacements existants. Les marqueurs `620..627`
lient chaque réglage aux quatre images correspondantes. Aucun état de
production ne change : les réglages exigent toujours le boot public sans
stockage, une image retirée et aucune opération en vol ; la révocation les
efface. Ni le nombre de sommets, ni l'ordre des dessins, ni leurs données,
shaders, mélanges ou régions mémoire ne sont modifiés. Les tests hôte suivent
les vrais liens et vérifient les seuls bits autorisés, y compris les refus
de portée, le retour à l'état initial et la conservation des résultats négatifs.
Le succès d'une variante ne masque pas le défaut des autres comparaisons et
ne constitue pas une qualification permanente.

L'essai `6701980af0c9a370045cc8763112df0b` du diagnostic `12` reçoit ses
159 traces et 120 images acceptées. Les trois interventions reproduisent
exactement le défaut initial : 361/512 écarts en magenta entrelacé, 502/512
avec les shaders ordinaires, contre zéro pour les références groupées.
Ces réglages ne corrigent pas le rendu. GPU15 est restauré et sa relecture
`523f814e8c1ea9e9e8c0c5c66b33d2a2` est enregistrée (4,231 V, 25 °C).

Le diagnostic `13` conserve intégralement la charge et le protocole de `12`.
Une seule propriété du chemin GPU change : les pages de scène modifiables
reçoivent l'attribut de partage interne `SH=0b11`. Les positions et variables
produites par les sommets, le tas/contexte du tiler et les surfaces conservées
circulent entre moteurs GPU ; une lecture correcte après la vidange terminale
ne prouve pas leur visibilité pendant ces échanges. Le constructeur de PTE du
noyau d'origine (`0x696cb8`) a été exécuté hors ligne pour 24 combinaisons :
`KBASE_REG_SHARE_IN=0x200` ajoute bien `0x300` sans changer permissions, NX,
adresse ou indice MEMATTR. L'oracle est conservé dans
`artifacts/device-lab/interactive-display-20261112/pixel13-original-shareability-oracle.json`.

Cette comparaison est limitée à `lab-pixel-readback`, donc au boot public sans
stockage. Les pages de code/entrées/atlas en lecture seule, les pages de garde,
la taille des réservations et les PTE de production restent identiques. Le test
hôte décode les tables réelles et vérifie chaque page, y compris les permissions
et les trous invalides, avec et sans cette fonctionnalité. Aucun attribut CPU,
registre de cohérence du SoC, délai ou mécanisme de cache n'est changé. La cause
reste une hypothèse tant que la comparaison matérielle n'a pas été reçue.

L'essai `834717a1a260874e3a09335b199122f8` du diagnostic `13` reçoit ses
159 traces et 120 images acceptées, avec fermeture électrique et retour
confirmés. Le seul changement de partage interne ramène à zéro les écarts
des formes/textes entrelacés (502 puis 501/512 auparavant), des quatre
positions de gestes UI à froid et à chaud (494 à 509/512), et du fragment
magenta entrelacé (361/512). Les variations de rasterisation restent dans
le rapport ; aucune n'est nécessaire à cette correction.

La politique `SH=3` des pages de scène modifiables est donc intégrée dans
le BSP commun au laboratoire et au système permanent. Les pages en lecture
seule, permissions NX, gardes, réservations, barrières CPU, vidanges GPU et
révocations gardent leur contrat. Aucun changement dans les vues ni dans
les pilotes électriques. Le parcours n'est cependant pas déclaré conforme
dans son ensemble : les textures de texte conservées présentent encore
96/512 écarts (maximum 25) en quad entier, contre 1/512 (maximum 2) avec
découpage. La texture mixte en quad entier conserve 130/512 écarts
(maximum 10), contre zéro avec découpage. Ces différences sont conservées
dans `pixel13-interpretation.json`, sans relever la tolérance de 1. La
stabilité en interaction sur l'écran installé reste à vérifier.

Le diagnostic `14` conserve ces 48 comparaisons et le seuil RGB de 1. Il
ajoute la sélection exacte du filtre pour les couches conservées : une
copie 1:1 dont la translation est un nombre entier de pixels physiques
échantillonne le texel correspondant, sans mélanger ses voisins. Les glyphes
conservent leur anticrénelage déjà rasterisé. Une translation fractionnaire,
une différence de résolution ou un lot contenant une seule copie non alignée
conserve le filtre linéaire. Ce choix ne réduit pas la qualité et ne modifie
ni scène, dégâts, blend, allocation, ni cadence. Son prédicat entier commun
appartient à `gen_graphics::batch`; le BSP traduit le résultat en sampler.
Le parcours supplémentaire visite uniquement les couches d'un lot, au plus
256 dessins sur cette carte ; l'état du pass gagne deux dimensions `u32`.
Les tests refusent les translations fractionnaires, lots mixtes, échelles
différentes et débordements. Le test natif décode le sampler depuis la vraie
chaîne VS/tiler et conserve l'ordre et les capacités. La comparaison sur
matériel reste nécessaire pour conclure sur les écarts résiduels.

L'essai `a8c1a877a0682f5b6ec4638a1522c2b4` du diagnostic `14b`, session
`10397da4cf18d43ce04713c8e04b9c7b`, reçoit les **159 traces**, 120 images
acceptées et les 48 comparaisons complètes. Aucun échantillon ne dépasse le
seuil inchangé de 1 ; l'écart maximal de composante vaut 1/255. Les six cas
de texte et les six cas mixtes, directs ou conservés, passent, ainsi que les
positions de geste à froid/chaud. Le rapport confirme la fermeture du GPU,
la restitution électrique et une erreur nulle. Les pixels sont publics ;
aucun contenu du coffre ni du schéma de l'utilisateur n'est collecté.

Le maximum par cas vaut 110 910 µs, le total 4 101 925 µs et l'encodage
35 550 µs pour la campagne complète. Ces compteurs ne mesurent pas les FPS
physiques. Les résultats avant/après sont conservés dans
`artifacts/device-lab/interactive-display-20261112/pixel14b-interpretation.json`.
La préparation initiale `14` n'avait pas atteint le matériel : le vérificateur
strict attendait encore dix tests de scène après l'ajout du onzième. Le
vérificateur contrôle désormais aussi le nom de ce nouveau test ; `14b` a
réussi ses 31 contrôles avant l'exécution.

Le candidat `release-qualification-20261113-16` embarque ces deux corrections.
Ses variantes permanente, prolongée, secours au démarrage et fermeture ont
chacune passé les 46 contrôles hors ligne. Elles dérivent d'un même ELF figé,
avec seulement 64 octets de politique de lancement différents. La variante
de fermeture est disponible sans imposer un nouvel essai séparé. Aucun de ces
contrôles ne vaut encore admission permanente ou stabilité tactile observée.

L'essai prolongé `16`, tentative `7127a98fd42b9da3d43e7fa7ddc077c0`,
réussit ensuite le cycle complet : **603 mesures de batterie, 453 présentations**,
veille/réveil, fermeture du stockage, retrait graphique et restitution du
chargeur. Aucune erreur de métrologie ou de transport du chargeur n'est reçue.
La température mesurée reste entre 24 et 25 °C. L'utilisateur confirme un
affichage stable avant et après le réveil, puis le retour autonome au Recovery,
également mesuré côté USB à **725,551 s**, sans commande hôte de reset.
La confirmation est enregistrée par le collecteur de qualification ; cet essai
réussi ne doit pas être rejoué pour remplacer l'observation des gestes réels.

Sur ce port USB, le courant moyen reste négatif pendant les deux périodes
éveillées (environ −249 mA). Une charge nette est mesurée en veille et en mode
charge, respectivement environ +198 et +227 mA. La continuité du chargeur est
vérifiée, sans conclure à une recharge nette écran allumé sur cette source.
Les compteurs de publication et leurs limites sont conservés dans
`artifacts/device-lab/interactive-display-20261112/release16-soak-analysis.json`.
Le secours avant démarrage des services, tentative
`bce627e7c9846fe548ed49148c80bacb`, rejoint le Recovery en **65,181 s**, sans
commande hôte de reset. L'utilisateur confirme le retour autonome et cette
confirmation est rattachée au même exécutable figé. GPU15 est ensuite restauré ;
le relevé `98` clôt cette restauration avant l'admission permanente.
Le relevé `96` avait montré une transition de charge active à charge terminée :
son BOOT était conforme, mais ses trois états de charge mélangés ont empêché
l'admission du secours avant toute écriture. Le relevé `97` a ensuite établi
trois états de fin de charge cohérents, sans modification des seuils.

Le relevé final `98`, session `50bbd4d88d9ff3cf610aa990e2272c85`, confirme le
BOOT GPU15 restauré et trois états cohérents de fin de charge. L'admission
permanente du candidat `16` satisfait ensuite ses **19 exigences**, sans blocage.
L'installateur écrit uniquement BOOT, conserve le volume chiffré et reçoit
l'acquittement du redémarrage. Le journal atteint
`awaiting_update_ui_observation` pour l'image
`5e296f6591f3acba3e82795856de131f988824c7f98301e650222a056f675eaa`.
Les gestes et changements de vue sont demandés avec le tactile actif dans
cette image permanente ; leur résultat n'est pas encore observé.

## Diagnostic terminal du système complet — 11 novembre 2026

Les essais courts du système complet reproduisent un retour en Recovery sans
rapport ordinaire. La cause exacte reste inconnue ; les succès du compositeur
et des parcours QEMU ne qualifient pas cette fermeture native.

Une faute fatale peut désormais exporter seulement une session et le type
numérique de la faute (ESR/PC/adresse pour une exception ; identifiant FNV de
source et ligne/colonne pour un panic). Aucun message de panic, chemin, clé,
objet du service, contenu de pile ou pixel n'entre dans ce rapport neuf.
Ce chemin ne s'arme qu'après le premier événement du parcours supervisé :
les mappings, l'USB public et le watchdog de secours ont alors été initialisés.
Le mode permanent ne l'arme pas.

Le CPU masque toutes les interruptions et ne reprend aucun propriétaire après
la faute. Le même transport EP0 PIO valide son handoff, sans DMA, allocation,
accès écran, transaction PMIC/RTC ou commande de stockage. L'export dure au plus
une seconde, n'alimente jamais le watchdog et ne change pas sa date de reset ;
une récursion se termine au halt existant. Il ne retarde donc pas le retour
indépendant ni ne prétend fermer un service dont la pile a fauté. Cette exception
au rapport après fermeture est limitée aux deux ou trois enregistrements de
faute ne donnant aucun accès à l'état vivant. Tout rapport fatal, même incohérent
ou mêlé à des succès antérieurs, interdit une qualification positive.

Les retours défensifs explicites sont distingués des fautes CPU : ils ajoutent
le marqueur négatif `4fe` et exportent le journal numérique public existant,
sans inspecter le service vivant. Les causes `480`/`481` (chargeur), `4e1`
(garde RTC) et `498` (parcours) restent visibles même sans pied de rapport normal.
Le même export PIO d'une seconde n'alimente aucun watchdog, ne touche pas
PMIC/stockage/écran, masque les IRQ et ne reprend aucun propriétaire.
L'admission du parcours a vérifié un watchdog matériel autonome hérité d'au plus
vingt secondes : sa dernière échéance reste inchangée durant cet export,
également pour une erreur de charge dont le watchdog est de quarante secondes.
L'export n'est donc pas une nouvelle attente entretenue par un feed. À son
retour, le chemin PSCI et le secours matériel existants terminent le boot.
Tout marqueur `4fe` invalide la qualification, même précédé de succès.
