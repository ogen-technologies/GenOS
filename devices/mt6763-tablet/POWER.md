# Alimentation — MT6763 / CRELANDER T40

Au 12 novembre 2026, le service résident du candidat GPU
`release-qualification-20261112-09` fonctionne dans le système complet sur la
tablette. L'essai court conserve 37 mesures fraîches, une recharge d'environ
230 mA en veille et en mode charge, la fermeture durable du volume et la
restitution ordonnée du GPU/PMIC, sans erreur de transport. La capture de la
tentative `d4fc0b8929028284548858a8fa267ea8` reste dans son dossier d'image sous
`state/devices/mt6763-tablet/updates/`. La tentative prolongée
`e55ca02d5954f9d6c5cff4ae813a698a` a ensuite réussi dix minutes : 602 mesures,
24–25 °C, recharge moyenne de 229 mA en veille/mode charge, fermeture durable
et retour autonome au Recovery, sans erreur. Le secours avant ouverture des
services est également observé (65,303 s) sur ce même exécutable. L'image permanente
`09` a été installée et démarre ; les défauts graphiques interactifs signalés
ensuite sont suivis séparément dans [GPU.md](GPU.md). Les protections électriques
et les délais du chargeur ne sont pas relâchés pour corriger ces défauts.

La lecture de référence `post-permanent09-20261112-76` conserve aussi un
REG05=0x81, distinct du 0x87 précédemment observé. La table 10 de la fiche
ETA6963 v1.7 vérifie ces deux octets complets : seuls CHG_TIMER/TREG passent
de 10 h/110 °C à 5 h/90 °C. Terminaison, JEITA, watchdog et activation du timer
restent identiques. En particulier EN_TIMER est nul dans les deux cas : le Lab
ne transforme donc aucun de ces états du firmware en protection native.
Seuls ces deux réglages sont reconnus pour interpréter le relevé de référence ;
la configuration native 0x99 et sa borne de 4 250 mV restent inchangées.
L'observateur du secours physique lit cette preuve comme référence uniquement,
sans accorder de portée à un futur essai ni élargir sa propre réserve Fastboot.

La référence `post-gpu11-20261112-79` montre trois états REG08=0xbc
(terminaison), un courant de −2,0 à −1,3 mA et une étiquette firmware
« Charging ». Le producteur du noyau conservé, exécuté par
`reference_power_check.producer_contract`, construit cette étiquette depuis
un événement distinct et le SOC ; il ne lit pas REG08. Le Lab accepte donc
les trois étiquettes identiques `Charging` ou les trois `Full` lorsque les
trois instantanés exacts du contrôleur prouvent la terminaison. Il garde
les limites précédentes de courant, tension, température, fraîcheur et dérive,
et signale le désaccord d'étiquette. Une fenêtre mixte, un état manquant ou
un courant de charge active avec la terminaison restent refusés. Cette lecture
de référence ne qualifie aucune protection native.

Le journal natif utilisait une copie complète, IRQ masquées, à chaque jalon de
démarrage ou du service. Il publie désormais une ligne et son en-tête : au plus
94 octets écrits, format conservé, signature publiée en dernier. Cela réduit le
travail qui peut retarder les polls PMIC sans modifier leurs délais. Un compteur
de 24 octets garde le nombre de commits, les octets écrits et la durée maximale
IRQ masquées ; il est exporté seulement dans le rapport numérique de l'essai.
La copie intégrale reste disponible pour le snapshot terminal USB. Les surfaces
privées, leurs effacements et les propriétaires de périphériques sont inchangés.

L'essai prolongé `15` (`2e31567e91e88e38c016a44b320015ae`) conserve
603 mesures et 54 alimentations du watchdog, sans faute de chargeur ni erreur
de métrologie. La batterie reste à 24–25 °C. Le courant moyen vaut environ
−247 mA écran allumé, +219 mA en veille et +227 mA en mode charge : la recharge
nette est donc observée dans les deux phases écran éteint. Les réglages sont
restitués en fin d'épisode. Le journal mesure au plus 315,462 µs par commit IRQ
masquées. Ces résultats appartiennent à ce rapport exact ; ils ne remplacent
ni l'admission permanente ni la validation des interactions graphiques.

Le rapport intégré conserve désormais l'AND/OR du statut du chargeur, l'OR des
défauts et la validité d'entrée pour **chaque** mesure fraîche de chaque phase.
Une batterie pleine est distincte d'une recharge positive : son maintien exige
terminaison et alimentation valide sur toute la fenêtre, aucun défaut/régulation
thermique, 4 080–4 250 mV et un courant compris entre −60 et +60 mA. Ces bornes
proviennent du réglage natif REG04=0x58 (4,200 V, reprise à −120 mV) et REG03=0
(terminaison à 60 mA), fiche ETA6963 v1.7, tables 8/9. Le plafond de protection
ne change pas. État manquant, mélange actif/terminé ou défaut transitoire ne
qualifient pas ce maintien ; le rapport garde `net_charge_observed=false`.

Ces quatre fenêtres et les étapes de fermeture ordonnée dépassent les 160
entrées précédentes après l'empreinte de démarrage réellement observée.
Le journal numérique passe à 192 entrées : +768 octets statiques, +2 496 octets
de scratch d'encodage, console totale de 14 988 octets sous la limite USB
existante de 16 Kio. Le test rejoue les 134 étapes observées, les 24 relevés de
fenêtre et les étapes terminales (168 entrées), sans augmenter une limite
électrique ni supprimer une preuve. L'observation conserve son plafond de
256 octets ; il n'y a aucun bitmap ni allocation par mesure.

## État actuel

L'image OGEN installée propose veille/réveil, menu système et arrêt natif selon
les limites décrites ci-dessous. Elle ne propose pas de commande d'extinction
par USB. Un maintien physique forcé de Marche/Arrêt a provoqué un redémarrage
sur cet exemplaire ; il ne constitue donc pas une procédure d'arrêt.

La copie exacte du recovery original, sauvegardée sous son empreinte vérifiée,
contient les entrées `Reboot system now` et `Power off`. Le parcours ci-dessous
utilise ce recovery conservé ; il ne remplace pas le boot OGEN et ne demande
aucun flash. L'extinction physique par ce parcours reste à confirmer par
l'observateur.

## Recharge et mesures : capacités distinctes

L'image CPU de retour mesure la tension via l'ADC du MT6356 et détecte la présence
du câble. Le candidat GPU ajoute le service résident de recharge décrit plus
bas et testé dans le parcours court. Le pourcentage est une
estimation par courbe de tension ; ce n'est ni une mesure de capacité restante,
ni un diagnostic de santé de la batterie. Un câble détecté ne prouve pas que le
courant recharge effectivement la cellule. L'écran éteint réduit la charge
du panneau sans prouver une suspension complète du SoC.

La lecture native isolée du chargeur a désormais réussi : neuf sélections,
contrôleur I²C et horloges restitués, sans écriture de réglage du chargeur.
Elle n'est pas encore un service de recharge dans l'image permanente.
Le relevé de référence complet conserve les douze octets en cache du pilote
d'origine. Sur cette unité, le contrôle natif hérité `0x0b` désactive
`CHG_CONFIG`, tandis que Recovery publie `0x1b`. Les consignes de tension
diffèrent également (`0x89` contre `0x59`) : activer simplement la charge en
conservant les autres réglages hérités serait incorrect.
Les champs sont documentés par la [fiche ETA6963](https://www.eta-semi.com/wp-content/uploads/2022/03/ETA6963_V1.7.pdf).
Les limites d'entrée, le courant, le timer et les protections doivent être
qualifiés ensemble ; copier la configuration Recovery n'est pas une admission.

Le DTB sauvegardé déclare `/i2c@11014000/eta696x@6b`, compatible
`mediatek,eta696x`, et le noyau exact contient les opérations ETA696x de
charge, courant, tension, watchdog et état. Les anciens journaux LK montrent
des accès à cette famille. La variante précise et l'état courant demandent
encore une lecture native ; aucune adresse ni limite de courant n'est copiée
automatiquement vers une autre carte.

Le recovery sauvegardé contient exactement le même noyau inspecté
(`1e4c55dd…`), donc le pilote d'origine. Il constitue une possibilité de
recharge provisoire à vérifier sur l'appareil, sans remplacer OGEN ni choisir
une action d'effacement. Cela ne prouve pas que ce recovery a effectivement
démarré ou que la batterie reçoit du courant. Un écran noir ou une brève
énumération Preloader ne permettent pas de le conclure.

Les essais du [laboratoire](DEVICE_LAB.md#admission-et-batterie-avant-un-essai) distinguent la
réserve de départ, le refus matériel de téléchargement et la restauration.
Les diagnostics USB peuvent réduire leur fenêtre d'affichage à 20 secondes
avec `--short-usb`, sans modifier les temporisations GPU/crypto ni désactiver
les protections d'alimentation. Une batterie réellement défaillante ne peut
pas être compensée par un contournement logiciel de ces protections.

## Accès maintenance et batterie faible

### Garde de secours du système natif en préparation

La nouvelle composition GPU/résidente arme la demande Recovery du RTC avant
l'ouverture des services. Le garde possède uniquement le bit 4 de `0xa34` ;
il refuse une demande Recovery ou Fastboot préexistante. Il vérifie l'identité
PMIC, l'inactivité RTC, la préimage, le déclenchement et la relecture exacte.
Les instructions du noyau et du LK sauvegardés servent d'oracles hors ligne ;
aucun code de ces firmwares n'est intégré au noyau OGEN.

Après la fermeture durable du système, le garde libère sa demande avant
l'arrêt volontaire. Si l'USB impose le mode charge, il se réarme avant la
reprise du chargeur. Le propriétaire occupe au plus 192 octets. Hors démarrage
et sortie terminale du diagnostic, chaque progression fait au plus une lecture
et une écriture, sans attente active ni allocation. Le canal PMIC reste détenu
entre transactions et en quarantaine après erreur ; les limites sont 500 ms
et 8 192 progressions, sans nouvel essai automatique.

Le watchdog hérité reste inchangé. Le modèle du garde et son oracle ne prouvent
pas encore un retour physique après panne : cette observation est distincte du
cycle armement/libération/réarmement et de l'admission permanente. Les sondes
isolées antérieures conservent leur retour Fastboot ; le système et son essai
intégré partagent le garde Recovery.

La sonde `runtime-recovery` ajoute une preuve distincte de perte de progression :
après fermeture du GPU et du chargeur, elle utilise le `halt` du noyau et ne
nourrit plus le watchdog. Elle n'émet pas de reset logiciel. Les setters
`mtk_wdt_mode_config` et `mtk_wdt_set_time_out_value` du noyau original sont
exécutés hors ligne pour contrôler les bits reset/IRQ/dual et l'encodage de la
période (63 cas). Seul un watchdog autonome hérité, horloge normale et période
d'au plus dix secondes (vingt secondes en mode dual), est admissible pour
cette injection. Aucun registre de configuration du watchdog n'est écrit.
Le retour physique et sa confirmation restent nécessaires ; ces modèles
ne prouvent ni le démarrage du Recovery, ni une panne avant l'armement du garde.

Le 11 novembre, la session `764711fd9d9c28c056b4e46abb0673a6`
(`runtime-recovery-20261111-03`) a exercé ce retour. Le rapport reçu conserve
le watchdog hérité `MODE=0x5d`, `LENGTH=0x5000` et le garde RTC armé. Le code
machine de l'arrêt contient uniquement le masquage des interruptions, `wfe`
et sa branche de boucle. Le Lab n'a envoyé aucune commande de reset après le
lancement et a retrouvé le même numéro de série, sur le même port USB, avec
l'interface ADB du Recovery `18d1:d001`, 110,183 s après le départ observé.
Cette durée comprend le démarrage initial et celui du Recovery ; elle n'est
pas la mesure de la seule période watchdog. L'opérateur a confirmé le retour
sur Recovery/« No command » sans toucher écran, boutons ou câble.

Les captures et la confirmation sont conservées sous
`state/devices/mt6763-tablet/runtime/runtime-recovery-20261111-03/`.
Le parcours intégré a présenté 38 images, pris 37 mesures et confirmé la
veille/réveil, la recharge écran éteint et en mode charge, puis la restitution
du chargeur. Cette preuve établit le retour après arrêt du noyau dans ce
scénario ; elle ne qualifie pas une corruption du boot, une panne antérieure
à l'armement RTC, la stabilité visuelle prolongée ou une autre image permanente.

Le 9 novembre, l'utilisateur a observé qu'une sélection de Fastboot mène à
un écran noir **sans câble**. Avec le câble, elle est suivie d'un logo batterie
faible puis d'OGEN. Recovery n'a pas non plus pu être rejoint. Ce sont des
observations distinctes ; l'écran noir seul ne prouve ni une extinction, ni
un Fastboot caché, ni une batterie défectueuse. Répéter ces mêmes combinaisons
ne fournit pas de mesure supplémentaire.

Lors du suivi, après un essai de recharge d'une heure sans amélioration signalée,
l'utilisateur a finalement pu ouvrir le menu Android Recovery. Cet accès est
une nouvelle observation positive, sans mesure du courant de charge ni
confirmation d'un retour Fastboot. Depuis ce menu, `Reboot to bootloader` est
le parcours vers Fastboot à vérifier ; `Apply update from ADB` attend une mise
à jour recovery et n'est pas le parcours d'installation des images BOOT OGEN.
Ne pas effacer ni formater les données pour retrouver cet accès. Conserver
l'intention de restauration en attente tant que son exécution n'est pas confirmée.

[`boot_power_check.py`](boot_power_check.py) rejoue hors ligne la décision
de tension dans le **LK exact sauvegardé**, après la sélection du mode.
La fenêtre `0x560205d2..0x5602062a` conserve un seuil de **3 450 mV** :

- sous ce seuil, les modes normal, Recovery et Fastboot demandent l'arrêt,
  même avec un câble présent ;
- le mode charge `8`, avec câble, passe au mode charge faible `9` et demande
  une attente de recharge ; sans câble, il demande l'arrêt ;
- à partir du seuil, ce premier contrôle laisse poursuivre les contrôles
  suivants. Cela ne garantit pas que Fastboot ou Recovery arrivera au bout.

Le contrôle vérifie 32 combinaisons aux bornes 3 449 / 3 450 / 3 499 / 3 500 mV.
La tension, le mode initial et la présence du câble sont injectés ; aucun accès
PMIC, appel d'arrêt, pilote de charge ou transport USB réel n'est exécuté.
Ce mécanisme est **compatible** avec le blocage observé, mais la tension au
moment de l'échec n'a pas été mesurée. Il ne faut donc pas le présenter comme
une preuve que la cellule est morte ou comme l'unique cause possible.

```sh
source scripts/env.sh
python3 devices/mt6763-tablet/boot_power_check.py \
  --bootloader-image state/devices/mt6763-tablet/diagnostics/lk.img \
  --output artifacts/devices/mt6763-tablet/lk-boot-power-check.json
```

Ce seuil de démarrage est distinct du seuil de téléchargement LK de 3 500 mV
et de la réserve de laboratoire de 3 700 mV. Aucun des trois n'est abaissé.
Les lectures anciennes dans OGEN/Fastboot ne remplacent pas une mesure au
démarrage. Les observations de l'unité restent dans son répertoire `state/`.

### Signification exacte des variables Fastboot

`battery_check.py` rejoue les instructions Thumb du LK inspecté : la routine
`0x56027f34` remplit un tampon lors de l'initialisation, puis `getvar:`
(`0x56029130`) retourne ce tampon sans nouvelle acquisition. Dans cette version,
`battery-soc-ok` est publié avec la chaîne **littérale** `yes`. Ce champ ne mesure
donc ni l'état de charge ni la santé de la batterie. Ces conclusions concernent
uniquement le firmware dont l'empreinte est vérifiée, pas les futurs appareils.

Le test injecte quatre tensions (3 000 à 4 200 mV), change la source entre deux
lectures et vérifie que la valeur reste mémorisée jusqu'à un nouveau remplissage.
Allocation, formatage, comparaison, acquisition et réponse USB sont simulés ;
aucun PMIC ni chargeur physique n'est exécuté. Ce test fait partie du contrôle
USB des images de diagnostic. `probe_power.py` expose ces deux sémantiques sans
abaisser les seuils. Plusieurs lectures identiques ne prouvent pas une tension
stable ; une hausse après Recovery ne qualifie pas à elle seule la recharge.

`maintenance --action refresh-fastboot` fournit maintenant une actualisation
bornée sans nouvelle image. Son oracle rejoue l'enregistrement et le handler
`reboot-bootloader`, la déconnexion USB et la préservation du bit RTC `0x2000`.
La demande est journalisée avant l'envoi unique. L'hôte exige ensuite une
disparition observée, une nouvelle énumération Fastboot sur le même port,
la même unité et la même géométrie. Il ne qualifie une tension récente que dans
cette fenêtre de 60 secondes ; une réponse `OKAY`, un simple changement de
numéro USB ou une reconnexion tardive ne suffisent pas. Un échec conserve une
demande incertaine, sans nouvel essai automatique. `finish` peut alors clore un
retour réellement observé, mais ne recrée pas une preuve de fraîcheur manquante.

Le cycle observé le 9 novembre a montré Fastboot → absence → Preloader → absence
→ Fastboot, puis **3 588 mV**. Il confirme le retour du bootloader et donne une
mesure récente ; il ne prouve ni courant de charge ni batterie défectueuse.
Après environ quatorze minutes de recovery, le retour suivant a annoncé
**3 763 mV** ; un retour ultérieur a annoncé **3 747 mV**. Les observations sont
archivées avec leur session. Une hausse de tension seule ne devient pas une
qualification de charge ; le [collecteur de référence](REFERENCE.md) prépare
maintenant les relevés du courant, de la température et de la santé.

L'image OGEN permanente actuellement installée ne possède ni pilote de recharge,
ni commande USB de maintenance, ni action utilisateur « Redémarrer en Fastboot ».
L'accès de diagnostic USB existe dans les images temporaires, pas dans cette
image permanente. Une correction compilée sur le PC ne peut donc pas y être
appliquée tant qu'aucun transport de maintenance utilisable n'est retrouvé.
La prochaine qualification doit porter sur la recharge effective et la
stabilité de l'alimentation, avant un nouvel essai GPU. Le menu recovery
ci-dessous et son retour Fastboot ont été retrouvés ; la stabilité prolongée
et la recharge effective restent à qualifier.

## Maintenance de recharge après installation OGEN

Le suivi du 9 novembre a rétabli Fastboot depuis le menu recovery. Le PC a
vérifié l'unité et la géométrie, puis LK a annoncé **3 557 mV** (`soc-ok=yes`).
Cette valeur ne prouve pas une mesure fraîche ni un courant de charge ; elle
reste sous la réserve de laboratoire. La restauration BOOT OGEN réservée a
ensuite reçu `Writing 'boot' OKAY`, sans redémarrage ni écriture de recovery ou
du volume utilisateur. Le journal d'installation est resté en Fastboot après
clôture de l'intention BOOT.

[`maintenance.py`](maintenance.py) fournit maintenant un parcours distinct
des essais : inspection, demande du recovery de référence, puis constat du
retour Fastboot. Il exige la restauration OGEN acquittée, son unité, sa
réservation et l'absence de réglage USB à restaurer. L'intention est synchronisée
sur disque avant une commande unique ; un refus ou une réponse perdue conserve
la demande incertaine sans nouvel envoi automatique. Les captures restent dans
`state/devices/mt6763-tablet/maintenance/<empreinte-unité>/`.

[`maintenance_check.py`](maintenance_check.py) rejoue la déclaration exacte
`oem reboot-recovery`, son gestionnaire et le setter RTC : seul le bit `0x10`
de `0xa34` est ajouté à la valeur lue, puis le firmware demande le redémarrage.
Les transports RTC et reset sont simulés. Aucun writer de partition ou chemin
de démarrage du système Android normal n'est exposé par cet outil.

La première commande physique a été acquittée et l'utilisateur a observé
**« No command »**. Le recovery expose `18d1:d001`, avec le numéro de série de
l'unité, mais ADB répond **`unauthorized`**. Son ramdisk exact déclare
`ro.adb.secure=1` et démarre ADB afin de permettre l'activation USB pour la charge.
L'énumération et l'écran recovery ne prouvent toujours pas la recharge. Ne pas
remplacer ce dernier secours pour contourner l'authentification ADB. Le mode
sideload n'est pas un shell de mesure. Son emploi est désormais limité au
[collecteur Rust de référence](REFERENCE.md) vérifié, sans image de partition
ni script d'installation ; il reste séparé des essais du noyau OGEN.

Après environ onze minutes dans ce recovery, un nouveau retour Fastboot a été
observé par l'utilisateur et le PC. LK annonce alors **3 607 mV**, soit 50 mV de
plus qu'avant le passage. C'est un indice favorable, pas une mesure de courant
ni une qualification de la batterie. La première demande a été archivée avec
les deux observations. Un second passage a ensuite été demandé et son USB ADB
non autorisé est revenu ; il sert à prolonger l'observation de recharge, sans
installation ni nouvel essai GPU.

```sh
python3 tools/device-lab/main.py maintenance --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --action inspect
# Si une mesure Fastboot figée doit être renouvelée, sans demande en attente :
python3 tools/device-lab/main.py maintenance --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --action refresh-fastboot
python3 tools/device-lab/main.py maintenance --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --action reference-recovery
# Après le retour réel de la même unité en Fastboot :
python3 tools/device-lab/main.py maintenance --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --action finish
```

`finish` ne redémarre pas : il vérifie le Fastboot revenu, conserve les mesures
avant/après et archive la demande. Il ne transforme pas une hausse de tension
en qualification de recharge. L'absence de transport conserve la demande ouverte.
Ces actions de maintenance ne permettent ni nouvelle image, ni admission de test.

### Reprise physique vérifiée

`maintenance --action watch-rescue --reference-observation <résultat>` observe
uniquement le port USB de l'unité déjà revenue en Fastboot. La recharge de
référence et la relecture d'OGEN doivent être présentes avant cet essai.
L'opérateur débranche le câble, revient au menu physique des modes, sélectionne
Fastboot, vérifie son affichage sans câble puis rebranche. L'observateur attend
au plus 180 secondes, sans envoyer de redémarrage, de réglage ni d'image.

`maintenance --action confirm-rescue --screen fastboot-before-reconnect`
enregistre ensuite cette observation humaine. `not-fastboot` et `uncertain`
conservent un échec ; ils ne deviennent pas une réussite du secours. Il faut
également une disparition USB réellement observée, une nouvelle énumération
sur le même port, la même unité et la géométrie attendue. Une déclaration
humaine ne peut pas remplacer une reconnexion manquante. Un délai dépassé garde
la demande incertaine, sans redémarrage ou réessai automatique.

Si la disparition et le retour ont été entièrement enregistrés mais que la
première lecture d'identité Fastboot échoue, `confirm-rescue` peut reprendre
uniquement cette lecture. Le numéro d'énumération USB doit être resté identique
avant et après la vérification complète. Une absence de retour, un timeout ou
un autre périphérique ne peuvent pas être transformés en réussite. La capture
initiale, son erreur et son contrat restent conservés octet pour octet sous
`maintenance/<unité>/raw/` ; la confirmation porte sa propre révision courante.
L'unique ancienne révision d'observateur acceptée est explicitement épinglée
dans `V1_OBSERVER_CONTRACT`, après revue de son code de collecte. Aucune révision
inconnue n'est renouvelée automatiquement et aucune date physique n'est rajeunie.

Le vérificateur local interprète ces données et celles de maintenance séparément :

- `rescue.physical` lie la présence initiale en Fastboot avec câble, le passage
  par le menu physique sans câble, puis le retour USB vérifié ;
- `rescue.independent` exige une demande du recovery conservé, l'exécution
  effectivement observée du collecteur entre cette demande et le retour
  Fastboot. Le candidat GPU et l'UI OGEN ne participent pas à ce parcours ;
- `operation.clear` exige le cycle contrôlé `refresh-fastboot`, sa disparition
  et réénumération, puis une réserve de 3,7 à 4,2 V. Pour un candidat résident
  avec état du chargeur de référence vérifié, le plafond est 4,25 V, identique
  au contrôle du pilote natif et plus strict que la plausibilité de transport.
  Une simple reconnexion
  physique ne renouvelle pas une tension LK mémorisée. La preuve expire après
  120 secondes, comptées conservativement dès le début du cycle contrôlé.

La dérive maximale de 100 mV s'applique aux trois mesures prises dans le même
Recovery. Elle ne compare plus cette référence historique (valable 24 heures)
à un échantillon de démarrage LK sous une charge différente. Sur cette unité,
le relevé du 12 novembre à 4,169 V, environ 1 A de charge, puis le LK fraîchement
redémarré à 4,043 V illustre l'ancien refus malgré une réserve supérieure à
3,7 V. Attendre de retrouver la même tension ne qualifierait pas mieux le
secours ou le pilote. Le nouveau critère n'ajoute ni attente ni mémoire au
chemin natif ; ses bornes sont 3,7–4,25 V dans ce seul périmètre. Les mesures
de référence restent stables, récentes, complètes et liées au contrôleur ; la
réénumération et l'âge de la mesure LK restent obligatoires. Il ne prouve pas
une stabilité continue entre modes : essais bornés, secours indépendant,
surveillance native et qualification prolongée restent nécessaires. Les tests
couvrent le cas réellement observé, une recharge depuis une référence plus
basse, une référence instable, l'absence de portée et les deux frontières.

Les journaux plus récents en échec prennent priorité sur les anciens succès.
La collecte, la confirmation humaine et l'interprétation restent distinctes ;
aucun de ces résultats ne constitue une attestation cryptographique du matériel.

L'historique conserve sa borne de 128 journaux chronologiques de 64 Kio maximum.
Les pièces jointes USB et dossiers de captures ne consomment pas ces emplacements.
La découverte possède une borne distincte de 256 entrées au total, y compris
ces pièces jointes : au plus 128 vérifications de noms/chemins supplémentaires,
sans lecture JSON supplémentaire au-delà des 128 journaux. Aucun fichier n'est
déplacé ni supprimé ; les références et empreintes anciennes restent valables.
Un journal récent en échec reste prioritaire et une 129e opération est refusée.
Les tests couvrent ces limites, les accessoires, les symlinks et l'ordre des
échecs. Ce travail reste dans l'outil hôte, hors de l'UI et des pilotes natifs.

### Préparation native du relevé de charge

Le module Rust [`charger_observation`](port/src/charger_observation.rs) ne
connaît que les registres déclarés d'entrée, de contrôle, de timer, d'état et
d'identification. Une observation nécessite au plus sept lectures, une par appel
du service, avec contrôle d'identité et d'état avant/après. Une erreur ou un
changement termine l'observation sans résultat partiel ni répétition implicite.
Les registres de défaut potentiellement latched ne sont pas lus. Aucune
allocation, routine `unsafe`, modification électrique ou boucle d'attente n'est
introduite.

[`charger_check.py`](charger_check.py) exécute les six getters du noyau exact
pour les 256 octets possibles (1 536 cas), avec transfert I²C et verrous simulés.
La fixture commune alimente aussi les tests Rust. Huit demandes de configuration
sont interceptées hors matériel pour vérifier les masques des champs de contrôle ;
elles ne deviennent pas des écritures autorisées. L'adresse `0x6b` et le bus
`/i2c@11014000` restent propres à ce DTB. Le test non nul du registre d'identité
utilisé par le pilote d'origine est insuffisant pour qualifier une variante et
n'est pas promu en autorisation par OGEN.

```sh
python3 devices/mt6763-tablet/charger_check.py --snapshot "$ORIGINAL_SNAPSHOT" \
  --output artifacts/devices/mt6763-tablet/charger-read-contract.json
```

**La lecture isolée est raccordée au bus physique, pas à l'image installée.**
Les broches, horloges et restitution du contrôleur sont vérifiées sur l'unité.
Il reste à qualifier la mesure de courant et les protections avant d'activer
la gestion de recharge native.
Les codes d'état restent des observations, jamais une mesure de courant ou une
preuve de santé de batterie.

`charger_bus_check.py` complète l'audit hors ligne depuis le noyau et le DTB
exacts sauvegardés. L'audit graphique Device Lab inclut ce contrat d'énergie.
I²C1 est à `0x11014000`, adresse `0x6b` : les identifiants CCF 73 / 43 / 72
désignent respectivement les bits 22 / 18 / 21 de deux banques différentes.
Ils ne sont pas des numéros de bit à recopier. Les fonctions SDA1 et SCL1
viennent des broches 81 et 84, aux champs de mode 4 et 16 du registre `0x3a0`.
L'outil vérifie aussi tailles, fournisseur d'horloge, diviseur déclaré, IRQ et
tables de broches. Il ne lit ni ne modifie les registres du périphérique.

```sh
python3 devices/mt6763-tablet/charger_bus_check.py --snapshot "$ORIGINAL_SNAPSHOT"
```

Ce résultat prépare un transport natif précisément borné. Il ne prouve ni les
horloges/broches héritées en fonctionnement, ni la variante du circuit, ni un
courant de recharge, et conserve `charging_qualified: false`.

Le diagnostic `owned-probe --kind charger-read --usb-results --short-usb`
utilise maintenant un périmètre distinct des tests GPU. Il adopte seulement
un I²C1 déjà cadencé, avec SDA1/SCL1 dans leur mode vérifié, contrôleur inactif
et sans DMA ni reset actif. Le diagnostic froid lit DAIF et exige IRQ/FIQ CPU
masquées avant toute adoption. Un transfert firmware terminé peut laisser
START bit1 et le mot IRQ sur huit bits configurés : seul START bit0 signale le
transfert actif, comme dans le propriétaire PIO existant. La préimage IRQ est
sauvée, le masque est coupé avant le reset du contrôleur, puis restauré en dernier
après les autres réglages. Une valeur hors largeur est refusée.
Ce contrat reste réservé à l'entrée précédant le GIC/timer et les services ; il
n'autorise aucune prise de contrôle d'un bus en service. Un prérequis absent produit un rapport d'échec,
sans activer d'horloge ni changer de broche. Le registre de consigne est lu deux
fois autour des sept lectures d'observation ; identité et statut doivent rester
stables. Aucun registre de réglage du chargeur n'est écrit.

Le transport partage la séquence FIFO déjà testée pour le tactile, avec une
façade de lecture fixe pour `0x6b`. Chaque transaction expire après 20 ms ou
4 096 interrogations ; une interrogation en attente retourne immédiatement.
L'initialisation et l'attente de ce diagnostic froid précèdent l'UI et ses
services. La configuration inactive du contrôleur est conservée puis relue
après restauration ; les bits d'horloge doivent être identiques. Le rapport
USB est lié à l'unité, à l'image et à sa session, avant le retour automatique
Fastboot après 20 secondes et la restauration OGEN déjà prévue par le journal.

Les modèles couvrent l'adresse et les sélecteurs permis, les neuf lectures,
NACK, FIFO incomplet, compteur figé/inversé et échec de préparation. Ils ne
prouvent pas encore le fonctionnement matériel de ce transport. Le dossier de
campagne distingue `native-charger-registers` de la recharge et des protections
natives ; un succès de lecture ne permet aucune installation permanente.

Le premier essai `charger-read-20261111-02`, session
`fa50e954f00554801efc2aa5e03aa14f`, a livré un rapport cohérent : broches et
horloges attendues, mais refus `0x103` (contrôleur occupé) sans observation
complète du chargeur ni preuve de restitution du contrôleur. Le rapport ne
distingue pas l'adoption initiale d'un démarrage de transaction ultérieur ;
il ne prouve donc pas que le circuit de recharge est défaillant. Le protocole
v2 conserve désormais START, masque/statut IRQ, CONTROL, reset, diviseurs,
longueurs et DAIF même lors d'un refus. Un résultat de lecture v2 exige aussi
la preuve d'adoption froide. Les champs de recharge/protection restent faux.

L'essai `charger-read-20261111-03` a ensuite conservé START `2`, masque IRQ
`0xF8`, CONTROL `0x38`, statut `1`, reset `0` et DAIF `0x3C0`. Le nouveau refus
vient des critères d'adoption, sans lecture complète du circuit. L'oracle du
pilote d'origine reprend désormais exactement cette image inactive : il
programme bien une lecture répétée de `0x6b`, un octet, puis START `1` avec un
masque IRQ `15`. Il s'arrête avant ce START matériel ; il ne simule ni le bus ni
une réponse du chargeur. La correction utilise le bit actif et conserve le mot
IRQ, en gardant le refus DMA/reset et le masquage CPU. Elle ne convertit pas ce
rapport échoué en réussite historique.

## Commande native et service différé

Le service V2 a réussi sur cette unité (`charge-trial-20261111-03`, session
`e3ad348176cb0b07773311a957b94230`) : treize relevés, réarmement du watchdog,
désactivation, préimages I²C et PWM restituées. Écran éteint, le courant mesuré
était positif, de 186,7 à 208,6 mA ; écran allumé, il restait négatif, de
−220,9 à −208,1 mA. Ce résultat qualifie cette commande temporaire et confirme
une recharge dans la phase sombre. Il ne qualifie pas encore la recharge sous
la charge graphique de l'OS complet.

Le candidat natif dispose désormais d'un propriétaire résident dans
`core-preview/runtime/system_charge.rs`, qui réutilise le même exécuteur et la
même politique. Il progresse hors du dessin et des interruptions ; ses échéances
réveillent la boucle indépendamment des dommages graphiques. L'UI consomme une
copie des mesures et ne lance plus une seconde conversion batterie. Le service
suspend la recharge sur retrait du câble ou mesure hors plage et attend une
nouvelle mesure avant reprise. Les erreurs de transport restent terminales.
Le signal de défaillance reste visible pendant la fermeture I²C, avant son état
final ; une pause thermique ou un retrait de câble ne déclenche pas ce signal.
L'acquisition tactile synchrone est différée pendant les transactions résidentes
de charge et de mesure. Plusieurs lectures tactiles d'environ 8 ms peuvent sinon
épuiser le délai ADC de 50 ms sans dépasser individuellement le délai WACS de
20 ms. Le minuteur de maintenance existant, les limites et les préimages restent
identiques ; les entrées déjà reçues et les fences d'affichage progressent.
Le passage au firmware attend la fermeture du GPU **et** du chargeur. Une
écriture de charge incertaine demande immédiatement le retour au firmware.

La portée résidente accepte la régulation rapide à partir de 3 120 mV,
frontière du préconditionnement ETA6963 ; elle ne commande pas la recharge
sous cette frontière. Ce seuil n'abaisse pas la réserve de 3 700 mV exigée
avant un transfert. Les limites restent 500 mA à l'entrée, 240 mA de charge,
4,2 V de consigne, 60 mA de précharge/terminaison, timer de sécurité de cinq
heures et protections JEITA actives. La plage basse résidente est couverte
par modèle ; elle n'est pas encore mesurée sur cette tablette. Le watchdog
de 40 s ne constitue pas un arrêt sûr : son expiration peut rétablir une limite
de courant supérieure. Le verrou logiciel `may_charge` n'est donc effacé
qu'après relecture stable prouvant la désactivation.

L'essai distinct `runtime-trial` exécute le vrai noyau, le compositeur natif,
le tactile et ce service : veille à 8 s, réveil à 18 s, demande normale de
redémarrage à 26 s. L'épisode échoue après 32 s, avec retour Fastboot au plus
tard à 45 s et rapport USB après fermeture. Le stockage et le réseau sont
indisponibles. Le Lab exige ses marqueurs, contrôles et portée propres : un
ancien diagnostic de scènes ou de charge ne peut pas lui prêter son admission.

La politique de référence accepte les états de fin de charge cohérents pour
cette portée temporaire de 45 s, en plus des anciens diagnostics de 20 s.
Cette durée sert à observer deux réarmements et dix secondes de veille avec
le service natif surveillé ; les seuils de réserve, dérive, température,
courant et santé restent inchangés. Le cas non surveillé de 45 s reste refusé.
Le bilan conserve séparément le courant négatif écran allumé et le courant
positif en veille ; aucun de ces relevés ne devient un permis permanent.

Le premier parcours intégré (`runtime-trial-20261111-01`) a renvoyé son rapport
mais a échoué avant toute image GPU et avant activation de charge. Deux défauts
de composition étaient absents des essais isolés : la variante USB omettait la
capture froide GPU et le chargement du firmware tactile commençait après la
première transaction différée du chargeur. L'entrée tactile achève désormais
sa préparation avant les interruptions et la boucle résidente. La capture
d'appartenance du chargeur reste froide ; le budget de son premier instantané
commence avec sa première requête, sans prolonger une transaction commencée.
Le modèle vérifie explicitement cette distinction et le refus d'une réponse
tardive. La trace conserve aussi la cause typée d'échec d'ouverture GPU et
l'erreur I²C avec l'intervalle entre passages du service. Le résultat matériel
de ce premier parcours reste un échec, jamais une preuve d'installation.

Le parcours `runtime-trial-20261111-03` a ensuite présenté 28 images GPU,
collecté 19 mesures et observé en veille un courant positif de 183 à 213 mA
(moyenne 198 mA), contre une décharge moyenne de 284 mA écran allumé.
Le contrôleur I²C et les registres du chargeur ont été restitués, le GPU retiré.
Le parcours reste **incomplet** : l'éclairage est revenu avant le réveil prévu,
aucune phase de réveil/redémarrage n'a été validée. La cause de ce réveil
anticipé n'est pas déduite des seuls compteurs tactiles.

Le rapport distingue désormais la fermeture effective du chargeur de la
continuité de mesure, sans assouplir les critères globaux. Le scénario commun
émet une cause typée en cas d'échéance manquée, d'état écran inattendu ou de
requête concurrente (`0x498` : code, temps écoulé). Six résumés bornés comptent
appuis, relâchements et boutons par phase (`0x4c8..=0x4cd`), avec 96 octets de
compteurs et sans coordonnées ni contenu. Les entrées continuent d'emprunter
le parcours normal. QEMU vérifie le cycle complet et le refus explicite d'un
réveil externe anticipé ; ce contrôle ne remplace pas l'essai matériel.

Le parcours `runtime-trial-20261111-04` a ensuite terminé les trois phases :
37 images GPU acceptées, 28 mesures et deux réarmements du watchdog chargeur,
sans erreur GPU, I²C ou de cycle. En veille, le courant mesuré est de 187 à
207 mA (moyenne 197 mA) ; écran allumé, les moyennes restent négatives
(-262 mA avant veille, -293 mA après réveil) avec les limites conservatrices
actuelles. Cela établit le fonctionnement intégré borné, pas un débit physique
de 37 FPS ni une recharge nette dans tous les usages.

Le premier décodeur confondait la couverture de redémarrage avec le réveil.
Le rejeu des événements bruts ordonnés corrige cette interprétation en conservant
le rapport original et sa capture. Aucun nouvel essai physique n'a été requis
pour cette correction ; le réveil anticipé de l'essai 03 reste un échec distinct.

### Mode recharge sans interface en développement

Le BSP décode désormais le tag `atag,boot` de LK : seuls 0 (système) et
8/9 (charge/charge faible) sont admis. La présence d'USB ne suffit pas à choisir
ce mode. À froid, il conserve le service résident mais évite le démarrage GPU
et le chargement du firmware tactile. À chaud, le refus PMIC d'éteindre avec
un câble branché permet d'entrer dans le même mode après fermeture durable et
retrait de l'affichage. Le bouton physique reste lu par son propriétaire PMIC.

Les trois parcours du noyau sont validés en QEMU ; la lecture du tag et les
décisions temporelles sont couvertes par modèles. L'entrée physique de ce
nouveau mode, la recharge prolongée et le secours du candidat permanent restent
à qualifier. Le mode ne change ni la consigne, ni les limites ETA6963, ni
l'exclusion du préconditionnement sous 3 120 mV. Le comportement avec une
batterie faible n'est donc pas déclaré résolu par ces seuls tests.

Le prochain épisode intégré ajoute ce mode en fin de parcours : fermeture
normale demandée par le système à 26 s, reprise du même propriétaire I²C sain,
huit secondes sans UI ni GPU, fermeture puis rapport USB. Le relevé final
conserve les compteurs cumulés des deux périodes de service. Les preuves
antérieures ne sont pas renommées en réussites de cette nouvelle étape.

L'essai `power/charge-trial-20261111-02`, session
`dc2d86b045ce502140c4b7c2a9e656f9`, a vérifié la configuration bornée, l'activation,
le réarmement du watchdog, la désactivation et la restitution des registres ainsi
que du contrôleur I²C. Ses treize relevés indiquent toutefois une **décharge nette
d'environ 207 à 231 mA**, écran allumé et CPU actif. Ce succès de commande ne
qualifie donc pas encore la recharge effective ni une installation permanente.

Le propriétaire pur `port/src/eta6963/service.rs` réutilise la politique
`eta6963::Owner`, les instantanés stables et les transports existants. Il garde
une seule requête en cours, mesure chaque seconde, refuse de nourrir le watchdog
avec des mesures périmées et conserve une demande d'arrêt jusqu'à la fermeture.
Une erreur de mesure permet encore de désactiver via I²C ; une écriture I²C
incertaine devient terminale et n'est pas répétée. Le budget est de 320 octets
pour la politique et de 800 octets pour son exécuteur BSP, métrologie comprise.
Les 3700 mV minimaux sont la réserve du diagnostic court, pas une limite validée
pour une future politique de recharge des batteries déchargées.

Le diagnostic V2 exécute ce service avec des réveils différés et `WFI`, au lieu
d'une attente active. Il conserve les treize relevés et la limite totale de
20 secondes, puis coupe le rétroéclairage après le septième relevé et le
restaure après l'arrêt du chargeur. Le Lab compare les courants des phases
éclairée et sombre, conserve temps actif/réveils et vérifie les préimages PWM.
La métrologie conserve le verrou WACS2 pendant chaque transaction ; une erreur
incertaine le met en quarantaine. Ces résultats restent distincts des preuves
requises de recharge continue, de protection et de secours. Aucun accès au
coffre et aucune conversion de volume ne sont présents dans cette image.

## Métrologie native avant activation de la charge

Le diagnostic explicite `power-read` regroupe la lecture du chargeur, trois
mesures ADC batterie/thermistance, trois lectures de jauge de courant et la
tension d'alimentation de la thermistance.
Il ne démarre ni GPU, ni UI applicative, ni stockage. Son rapport USB public
conserve les valeurs brutes, y compris les conversions ADC déjà terminées
si une mesure suivante échoue. Le retour Fastboot est armé avant les mesures.
Cette image reste temporaire et ne commande aucun réglage de recharge.

Les propriétaires Rust `pwrap::analog::Adc` et `pwrap::gauge::Current` utilisent
les transactions WACS2 différées communes, une seule observation et au plus
une commande/acquittement par appel, sans allocation. Chaque propriétaire
occupe au plus 160 octets ; ses échéances sont de 50 / 100 ms, avec 4 096 appels
maximum même si le compteur est figé. Les attentes de conversion/latch sont
différées. Seul ce démarrage froid de diagnostic les pilote dans une boucle
bornée, hors de toute cadence UI ou interruption. Le bail PMIC exclusif est
conservé jusqu'à la fin et mis en quarantaine sur réponse incertaine.

`gauge_current_check.py` exécute les instructions exactes du getter de courant
et des deux chargements DTB du noyau sauvegardé. Ses 18 valeurs alimentent une
fixture Rust commune ; neuf tests couvrent arrondis, erreurs à chaque transfert,
restauration du latch, échéances, compteur figé et rebouclage. Les descripteurs
ADC et le canal de thermistance sont vérifiés sur ce même noyau/DTB.
Les écritures permises sont les commandes de mesure `1 / 8 / 0` du latch
et les trois bits de demande ADC ; aucun réglage de calibration, régulateur,
chargeur ou remise à zéro du compteur de charge n'est accessible.

La conversion de courant reproduit les paramètres du firmware (`R_FG_VALUE=10`,
`CAR_TUNE_VALUE=93`) et ses arrondis. Cela n'est pas une calibration physique.
La tension de thermistance reste une tension : aucune température n'est
inventée tant que le pont et la courbe de la carte ne sont pas qualifiés.
Le résultat conserve donc `native_charging_qualified=false` et
`native_protections_qualified=false`, même après trois lectures réussies.

Le premier essai natif a relevé trois tensions de 4 227 à 4 230 mV et une
thermistance à 819–820 mV. La jauge a été refusée à l'adoption, avant ses
commandes de mesure : l'adaptation avait confondu l'adresse directe `0x508`
avec un identifiant de champ. La version 2 corrige cette adresse, conserve la
lecture du courant `0x514` résolue par la table des champs, et exécute maintenant
les wrappers originaux jusqu'aux frontières PWRAP et message SSPM simulées.
L'ancien résultat reste un échec de jauge ; il ne qualifie pas cette correction.
Le canal VBIF est lu après les mesures précédentes pour conserver leurs
résultats même s'il est indisponible. Aucun balayage arbitraire n'est effectué.

## Arrêt provisoire par le recovery original

1. Débrancher l'USB pour éviter le retour en mode charge.
2. Maintenir Marche/Arrêt + Volume haut jusqu'au menu des modes, puis relâcher.
3. Choisir **Recovery** avec Volume haut et valider avec Volume bas.
4. Si **No command** apparaît, maintenir Marche/Arrêt et appuyer brièvement
   sur Volume haut pour ouvrir le menu recovery.
5. Sélectionner **Power off** avec les touches de volume, puis valider avec
   Marche/Arrêt. Laisser l'USB débranché.

Ne sélectionner ni **Wipe data**, ni **Factory reset** : ces actions effaceraient
le volume utilisateur OGEN et ne sont pas nécessaires à l'extinction.

Une disparition USB ne prouve pas que la tablette est éteinte. Vérifier sur
l'appareil que l'écran reste éteint sans nouveau logo ou démarrage.

## Nouvelle version du BSP

Les [contrôles système communs](../../docs/system-controls.md) sont implémentés.
Le BSP d’installation permanente fournit un échantillonnage de Marche/Arrêt
via PWRAP : appui court pour veille/réveil, maintien pour le menu. Les images
de diagnostic et d’initialisation du volume n’activent pas cette capacité.

L’arrêt utilise la séquence minimale du PMIC MT6356 : identité `0x5640`, absence
de chargeur, RTC BBPU `0x4301` et déclenchement, puis libération du seul bit
POWER_HOLD. Les autres champs du registre sont préservés. Les lectures,
attentes et écritures sont bornées ; une écriture incertaine interdit de rejouer
la séquence. Le redémarrage utilise l’appel PSCI SMC déjà qualifié sur cette carte.
Le stockage est synchronisé et le coffre fermé par le superviseur avant ces appels.

Avec un chargeur/USB détecté, l’arrêt est refusé avant toute écriture PMIC et
l’interface demande de débrancher le câble. Un démarrage limité à la charge
n’est pas encore porté ; un écran noir ne vaut pas preuve de coupure électrique.

`power_check.py` vérifie hors ligne les instructions exactes des fonctions
d’arrêt et des getters de la sauvegarde originale. Les tests Rust contrôlent
les trois écritures autorisées, les champs conservés, le refus avec chargeur,
les identités erronées et les erreurs de bus. Le lot d’acceptation d’une image
permanente exige ce contrôle supplémentaire et un marqueur de capacité natif.
Aucun code du noyau original n’est lié à OGEN.

Les contrôles système ont été déployés avec la mise à jour des schémas de
déverrouillage ; OGEN et le tactile sont observés. La coupure électrique complète
et le redémarrage après extinction doivent encore être observés sur cette carte.
Le recovery conservé reste le parcours de secours décrit ci-dessus.

## Rétroéclairage et veille

La HAL distingue la présentation de pixels noirs de l’alimentation lumineuse
du panneau. Après présentation de l’image publique/noire, le superviseur publie
`display::Power { on, brightness }`. Le BSP permanent possède DISP_PWM0
`0x1100e000`, vérifié par le DTB et la liaison `lcd-backlight`, mode 5.

Le pilote vérifie la période héritée de 1 024 ticks et mémorise le niveau reçu.
La veille écrit un duty de 1, coupe uniquement le bit d’activation et envoie le
pulse commit 1 puis 0. Le réveil présente d’abord l’écran verrouillé, puis
rétablit le duty correspondant à la luminosité choisie. Les autres champs,
fréquences, horloges, pinmux et alimentations restent conservés. L’activation du
réglage matériel remplace le voile de luminosité logiciel pour éviter de
réduire deux fois la lumière. Une configuration non reconnue ne reçoit aucune
écriture ; une erreur est retenue dans le diagnostic de session.

`backlight_check.py` exécute hors ligne le setter du firmware exact avec des
registres synthétiques et compare les écritures d’extinction/réactivation.
Les registres de ce contrôleur diffèrent selon les SoC ; aucune adresse ni
séquence n’est transférée automatiquement à une autre carte. Le mécanisme
général est aussi décrit par le [pilote de référence MediaTek](https://code.googlesource.com/linux/torvalds/linux/+/a406b8b424fa01f244c1aab02ba186258448c36b/drivers/pwm/pwm-mtk-disp.c).
Aucun code de ce pilote n’est lié ou exécuté par OGEN.

Les images de diagnostic et d’initialisation désactivent cette capacité par un
marqueur vérifié à la qualification. **La coupure lumineuse complète et le réveil
correct ont été confirmés sur l’image `5143…` le 8 novembre 2026.** Ce chemin concerne le rétroéclairage ;
la suspension basse consommation du SoC et du lien DSI demeure un chantier séparé.
