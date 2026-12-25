# Collecte depuis le recovery conservé

Si l'utilisateur a déjà ouvert le Recovery après une restauration BOOT et une
politique USB acquittées, la collecte peut partir directement de son mode ADB
sideload. Le Lab relit la réservation et conserve cette entrée manuelle dans le
reçu ; il ne fabrique pas de commande Fastboot ni de preuve de recharge. Une
maintenance existante incertaine reste bloquante. Cela évite un aller-retour de
modes sans retirer la lecture comparative du BOOT restauré.

Ce collecteur de laboratoire mesure l'alimentation de référence et relit les
octets BOOT OGEN déjà restaurés. Il répond au cas où Fastboot ne fournit qu'une
tension mémorisée et où l'ADB du recovery refuse un shell. Il n'appartient ni au
noyau OGEN, ni à son runtime applicatif, ni à un futur pilote de recharge.

## Contenu et limites

`reference-probe/` est un petit programme Rust AArch64 statique, sans allocation,
chargé en RAM par le recovery original. Il utilise uniquement ses appels système
Linux. Aucune bibliothèque Android, image de partition ou script d'installation
n'est inclus dans le paquet. Le recovery lui-même peut écrire ses journaux et
son état de démarrage habituel : l'absence d'écriture du **collecteur** ne signifie
donc pas que le recovery entier fonctionne sans écriture.

Avant toute lecture, le programme vérifie son pipe de sortie, ferme les autres
descripteurs usuels, arme SIGALRM à 45 secondes (75 pour le renouvellement borné
du journal du chargeur) puis installe `no_new_privs` et un
filtre seccomp. En cas d'échec, il termine sans lecture matérielle. Le filtre
n'autorise que la lecture, l'ouverture sans écriture, la fermeture, la sortie,
l'attente, l'horloge, `BLKGETSIZE64` et l'écriture dans le pipe du rapport.
Montage, exécution, redémarrage, écriture de stockage et modification du timer
sont interdits. Ce délai de processus ne peut pas garantir l'interruption d'un
pilote de référence bloqué en attente noyau non interruptible.

Les mesures sont brutes : tension, courant, température, état, présence USB et
santé, trois fois avec au moins dix secondes d'intervalle. Une valeur absente reste absente.
`reference_power_check.py` vérifie que les noyaux BOOT/recovery sauvegardés sont
identiques puis rejoue 39 cas des callbacks exacts : tension en µV, courant en
µA, température en dixièmes de degré et textes d'état. Le signe du getter de
jauge est conservé par le callback ; la mesure physique de cette jauge reste
nécessaire. Les champs et capteurs injectés dans ce modèle ne prouvent pas la
recharge. Ces unités correspondent au
[contrat power-supply Linux](https://docs.kernel.org/power/power_supply_class.html#units).

Huit cas supplémentaires exécutent les producteurs `battery_update` et
`battery_callback` du noyau sauvegardé. Ils montrent que **Good est assigné par
logiciel** lors de la mise à jour ; ce champ n'est pas une mesure des défauts
du circuit de charge. L'événement Full passe aussi par le SOC logiciel égal à
100. L'événement est injecté dans le modèle : ni le pourcentage, ni Full ne
prouvent à eux seuls la terminaison matérielle. Les tensions et températures
restent des observations distinctes. Le Lab ne doit jamais interpréter ces
libellés comme une qualification des protections électriques ou de la cellule.

Le modèle ADC rejoue aussi vingt acquisitions sur les deux canaux sélectionnés
par `is_power_path_supported` : 0 ou 10. Le code sauvegardé applique dans les
deux cas `floor(brut × 5400 / 32768)`, sans offset logiciel. Les échantillons
PMIC sont injectés ; ce test ne calibre pas le convertisseur analogique ni le
câblage de la carte. Un écart de tension ne peut pas être corrigé en soustrayant
arbitrairement une constante dans OGEN ou dans le Lab.

La relecture contrôle d'abord `mmcblk0p24`, son départ à 811 008 secteurs, sa
taille de 65 536 secteurs et la taille bloc de 32 Mio. Elle hache uniquement la
longueur de l'image OGEN réservée, avec un scratch de 4 Kio ; elle n'accède pas au
volume utilisateur. L'empreinte réelle et la comparaison sont affichées. Ce
résultat ne qualifie pas à lui seul un secours indépendant ou la charge native.

## Vérification et envoi

Le recovery sauvegardé (`4d0c37a9…2150c`) contient la clé **publique de test AOSP**.
Le conteneur utilise son format historique RSA/SHA-1 exclusivement pour ce
diagnostic. Cette clé publiquement connue n'authentifie pas un éditeur et ne doit
jamais servir aux mises à jour OGEN, aux apps ou à Gen-Cypher. L'outil vérifie
indépendamment la signature avec le module exact extrait de `res/keys`, puis
limite le ZIP à `update-binary`, son manifeste public et `scatter.txt`. La
politique OGEN reste distincte de cette compatibilité avec le recovery existant.

Ce firmware exige également une comparaison des partitions avant d'exécuter le
collecteur. Son `scatter.txt` contient les noms et **positions de départ en
octets**, pas les tailles ni un script de flash. Il est produit exclusivement
depuis la capture GPT native épinglée, dans l'ordre jusqu'à `userdata` ; les
valeurs Fastboot contradictoires ne sont pas utilisées. Le recovery compare
ces entrées à ses lectures sysfs et refuse un écart. Il ne reconfigure pas la
table dans ce contrôle. `reference_scatter.py` rejoue le parseur, les lectures
sysfs et le comparateur exacts avec I/O simulées : cas conforme, fichier absent,
fichier vide, nom modifié, position modifiée et divergence du périphérique. Les
six cas doivent rendre le résultat attendu, sans appel d'écriture flash.

Les références de format sont le
[lanceur recovery Android 9](https://android.googlesource.com/platform/bootable/recovery/+/android-9.0.0_r1/install.cpp)
et son [vérificateur](https://android.googlesource.com/platform/bootable/recovery/+/android-9.0.0_r1/verifier.cpp).
Les empreintes du recovery, de sa clé et des fichiers de signature publics sont
épinglées dans `reference_package.py`. Aucun téléchargement n'a lieu à l'envoi.

```sh
source scripts/env.sh
python3 tools/device-lab/main.py reference-probe --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --step prepare \
  --output "$NEW_REFERENCE_DIRECTORY"
```

La préparation exécute tests Rust, rustfmt et Clippy hôte/ARM64, puis le binaire
exact dans quatre modèles : succès, seccomp refusé, mauvaise partition et
capteurs absents. Elle ajoute les six cas du contrôle de partitions du recovery.
Tous les appels système sont interceptés ; aucun de ces modèles ne touche la
tablette. Les tests hôte couvrent aussi les paquets altérés, les changements
d'unité/port/source et les interruptions de l'envoi.

Après une demande `maintenance --action reference-recovery` et l'ouverture du
menu du recovery conservé, sélectionner **Apply update from ADB** uniquement
pour ce paquet préparé. Cette option reçoit ici un collecteur ; elle n'installe
pas une image BOOT OGEN. Garder le câble branché.

```sh
python3 tools/device-lab/main.py reference-probe --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --step run \
  --plan "$NEW_REFERENCE_DIRECTORY/plan.json"
```

L'envoi exige le journal OGEN restauré, la demande du recovery original, le plan
lié à l'unité et aux sources actuelles, le mode `sideload` et le même port USB.
L'intention est durable avant le transfert. ADB lit une copie mémoire scellée
du paquet vérifié ; un remplacement du fichier entre contrôle et envoi ne peut
pas changer les octets transmis. Une réponse perdue reste incertaine, sans
réessai automatique. Aucune commande de redémarrage n'est envoyée.

Si seul l'accusé final ADB est perdu, la transcription complète du tableau
peut terminer l'interprétation sans renvoyer le paquet. Le vérificateur exige
la session exacte, `Sandbox`, les octets et les deux moitiés SHA de BOOT,
les trois mesures et `OGEN REF FINAL`, liés au plan et à l'exécution déjà
journalisés. Une intention encore en attente, un rapport tronqué, étranger
ou dupliqué reste refusé. L'état de transport original n'est pas réécrit,
la date physique n'est pas renouvelée et l'avis
`reference.transport-confirmed-by-display` reste publié. Cette résolution
ne qualifie aucun autre essai ni l'installation permanente.

Recopier le tableau public et sa session après l'exécution. Une fin de transfert
ADB ne prouve ni l'exécution ni les résultats. Les fichiers `plan.json`,
`verification.json` et `execution.json` restent dans
`state/devices/mt6763-tablet/reference-probes/<session>/`. Revenir ensuite via
**Reboot to bootloader**, puis clore la maintenance avec `--action finish`.
L'essai GPU conserve ses admissions propres et reste distinct de cette collecte.
Le résultat final tient dans les neuf dernières lignes, avec son identifiant
de session à la fin : le menu recovery peut masquer les lignes plus anciennes.
Le modèle du collecteur vérifie aussi cette limite de visibilité.

La transcription doit contenir `OGEN REF FINAL <session>`, `Sandbox`, `BOOT match`,
les deux moitiés SHA lorsqu'elles sont disponibles et les trois lignes `S0..S2`.
Les valeurs absentes restent `-`. Enregistrer ce texte dans le dossier du plan :

```sh
python3 tools/device-lab/main.py reference-probe --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --step results \
  --plan "$NEW_REFERENCE_DIRECTORY/plan.json" \
  --observation "$NEW_REFERENCE_DIRECTORY/observation.txt"
```

Ce rejeu local refuse les sessions étrangères, doublons, rapports tronqués et
comparaisons de hachage incohérentes. Il garde les valeurs et l'incertitude du
transport dans un résultat distinct sans écraser une capture précédente. Il
ne transforme pas une transcription manuelle en attestation matérielle ni en
admission d'installation ; les critères de qualification restent séparés.

## Interprétation pour un diagnostic GPU court

### Consigne du chargeur : observation supplémentaire

Le profil optionnel `--profile charger-readback`, fixé à la préparation,
ajoute la lecture du circuit de charge d'origine aux trois relevés. Il ne
change ni la borne d'admission, ni la configuration du chargeur. Les 4,2 V de
l'enveloppe initiale sont une restriction du laboratoire, **pas un seuil de
défaut mesuré ni la tension maximale prouvée de la cellule**. La dépasser
refuse l'essai sous cette politique ; cela ne diagnostique pas une batterie
défectueuse. Les valeurs CV contradictoires du DTB ne suffisent pas à choisir
une autre limite. Il faut distinguer consigne actuelle, précision du capteur,
protections et caractéristiques réellement établies de la batterie.

L'adaptateur possède seul le chemin
`/sys/bus/platform/devices/eta696x/eta696x_access`. Ce chemin de liaison est
celui relevé dans l'inventaire de l'unité ; le chemin physique sous
`/sys/devices/platform/` n'a fourni aucun relevé dans le recovery. Le noyau
sauvegardé attache cet attribut au périphérique `/eta696x`.
`charger_access_check.py` rejoue ses
fonctions exactes `store` et `show` pour les cinq registres et les 256 valeurs,
avec succès/erreur I²C simulés (2 560 cas). Le pilote interprète une demande
d'un octet comme une **sélection de lecture** ; sa branche de configuration,
accessible à partir de quatre octets, reste interdite. Le pilote ignore les
erreurs de bus et renvoie alors zéro : la lecture ne constitue donc pas une
identification matérielle authentifiée. L'identité et la consigne sont relues
avant/après les champs d'état pour révéler une incohérence.

Ce profil requiert une autorité distincte du collecteur de base : deux filtres
seccomp successifs, au plus 256 instructions chacun (2 Kio de stockage fixe),
un seul descripteur supplémentaire, 21 sélections au total. Le premier filtre
autorise uniquement l'ouverture sans suivi de lien final du chemin immuable
ci-dessus. Après vérification de `SYSFS_MAGIC`, le second interdit toute
nouvelle ouverture en écriture, toute fermeture/réutilisation de ce descripteur
et tout changement de filtre. Les seuls appels `write` supplémentaires ciblent
un octet des cinq jetons `b`, `4`, `8`, `1`, `5` dans les pages ELF non modifiables.
Il n'existe aucune entrée utilisateur pour un chemin, registre ou contenu.
Aucune écriture de configuration électrique ni de partition n'est exposée.
La commande de lecture met à jour le cache logiciel du pilote de référence ;
ce profil n'est donc pas présenté comme interdisant tous les appels `write`.

Une interface absente ou étrangère remet les champs à `-`, sans recherche
automatique d'un autre chargeur. Le rapport conserve ses neuf dernières lignes
et ajoute à chaque ligne S0/S1/S2 `| C:` suivi de sept octets **en décimal** :
identité, tension, état, contrôle, timer, tension relue, identité relue.
Le schéma 2 ajoute `| E: étape résultat` : 9/0 signifie lecture terminée ;
1/2/3 distinguent ouverture, inspection du système de fichiers et type étranger,
4/5/6/7/8 distinguent repositionnement, sélection, repositionnement, lecture et
analyse. Le résultat négatif est le code d'erreur système exact. La version est
liée au manifeste préparé ; un ancien rapport sans ces champs reste archivable
et ne devient pas une observation réussie du chargeur.
Les registres de défaut pouvant être acquittés à la lecture sont exclus.
Les tests supplémentaires couvrent interface absente, mauvais système de
fichiers, refus du second filtre et erreur de sélection. Le modèle vérifie
aussi les pointeurs dans les données ELF immuables et l'intersection des deux
filtres. Le profil de base conserve son interdiction de toute écriture hors pipe.

```sh
python3 tools/device-lab/main.py reference-probe --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --step prepare \
  --profile charger-readback --output "$NEW_REFERENCE_DIRECTORY"
```

Ce nouveau relevé n'autorise pas à lui seul le GPU, la recharge native ou une
installation permanente. L'interprétation reste séparée et ne remplace jamais
un échec récent par une ancienne mesure favorable.

### Relevés déjà écrits par le noyau

Si l'ouverture du sélecteur est refusée (`E: 1 -13`), le profil distinct
`--profile charger-log` lit le journal noyau avec `SYSLOG_ACTION_READ_ALL`.
Il ne consomme ni n'efface le journal, ne change pas le niveau de console et
n'ouvre aucun fichier en écriture. Aucune permission Recovery n'est modifiée.
Le programme produit trois échantillons séparés d'au moins dix secondes. Le
schéma v2 attend le renouvellement d'un groupe âgé de dix secondes ou plus,
à raison d'une relecture par seconde, avec quarante renouvellements maximum
partagés entre les trois échantillons. Ce renouvellement répond à la cadence observée de vingt
secondes lorsque la charge est terminée ; les trois âges doivent toujours
rester strictement inférieurs à dix secondes pour l'admission. Un groupe
incomplet pendant sa publication reçoit la même relecture bornée ; le dernier
groupe est toujours retenu, sans retour au précédent. Les valeurs complètes
d'un contrôleur en défaut ne sont jamais réessayées pour chercher un état
favorable. Une erreur de lecture ou une attente interrompue termine l'échantillon.
Un journal figé reste refusé après la borne, même si le dernier état était bon.

Au pire, 43 captures réutilisent le même scratch de 64 Kio, avec 40 secondes
d'attente supplémentaires. Le délai du processus reste de **75 secondes** pour
ce seul profil (20 secondes entre mesures, 40 de renouvellement, 15 pour les
I/O). Le budget partagé évite d'épuiser une limite locale de dix secondes sur
un premier groupe encore incomplet. Le modèle rejoue une première publication
retardée de dix-huit secondes, les renouvellements périodiques, le journal
durablement tronqué et l'attente interrompue. Il vérifie les nombres exacts de
lectures et les deux intervalles de mesure ; aucune mesure manquante n'est
acceptée par assouplissement des critères. Les autres profils restent à 45 secondes et les essais
GPU à 20 secondes. Le filtre garde uniquement la lecture non consommatrice du
journal : aucune nouvelle écriture ou requête de registre n'est ajoutée.
Le scratch supplémentaire de **64 Kio** appartient seulement à ce collecteur
hôte de référence ; il n'est jamais ajouté à la boucle graphique ni à OGEN.

Le modèle exécute le véritable `eta696x_dump_register` avec son bus simulé,
vérifie l'ordre des douze registres et ses chaînes de format. Le parseur refuse
un groupe tronqué, désordonné, trop ancien (30 secondes), futur ou absent.
Le **dernier** groupe fait foi, même incomplet : aucune ancienne réussite ne
le remplace. Le modèle révèle aussi que le pilote peut conserver un octet de
cache après échec I²C ; le rapport est donc explicitement une observation du
journal du firmware, pas une lecture matérielle authentifiée.

Sur S0/S1/S2, `L:` donne identité, registre CV, état, contrôle, timer (octets
décimaux) puis âge en millisecondes. `E:` distingue lecture du journal (1),
analyse (2), horodatage/ancienneté (3), attente interrompue (4, schéma v2),
succès (9/0). Les valeurs restent `-`
en cas d'erreur. Le schéma est fixé dans le manifeste ; il ne peut pas être
confondu avec le profil de sélection directe. Le reste du journal, qui peut
contenir des informations privées, n'est pas affiché ni conservé : le scratch
est effacé par écritures volatiles après chaque capture. Les modèles du binaire
vérifient cet effacement, le refus d'accès, l'absence, la troncature et l'âge.

Après le retour Fastboot et la clôture de la maintenance, la collecte locale
peut joindre ce résultat aux contrôles du candidat :

```sh
python3 tools/device-lab/main.py qualify-local --device mt6763-tablet \
  --serial "$TABLET_SERIAL" --journal "$INSTALL_JOURNAL" --plan "$GPU_PROBE_PLAN" \
  --reference-observation "$NEW_REFERENCE_DIRECTORY/observation.result.json"
```

`reference_evidence.py` relit les mesures brutes et leurs empreintes, la session,
l'envoi achevé, le paquet exact et le journal de restauration. Il rejoue le
collecteur et le contrôle de partitions lors de la collecte ; les évaluations
suivantes restent des lectures locales bornées, sans processus ni USB.
Il interprète uniquement deux exigences :

- `power.baseline` : trois relevés à dix secondes d'intervalle, en charge et
  USB présent, libellé logiciel Good, tension de 3,7 à 4,2 V, courant positif
  de 50 mA à 2 A et température de 10 à 40 °C. La dispersion est limitée à
  100 mV, 300 mA et 2 °C. Cette enveloppe de laboratoire volontairement étroite
  ne programme aucun seuil matériel et ne mesure ni capacité ni autonomie.
  Cette voie de charge active conserve ses bornes. La voie distincte de
  terminaison ci-dessous couvre le maintien d'une batterie pleine.
- `restore.rehearsed` : restauration OGEN acquittée dans le journal, puis
  relecture de tous les octets de cette image avec son SHA-256 exact. La queue
  inutilisée de la partition ne fait pas partie de cette preuve. Une nouvelle
  restauration exige une nouvelle relecture.

Le temps retenu est celui de l'exécution, jamais celui d'une retranscription.
Un essai de référence ultérieur, même inachevé, annule la réutilisation du
précédent ; plusieurs interprétations ambiguës sont refusées. Le parcours
borne l'historique à 128 sessions et les fichiers d'une capture à 32.
Le secours physique, la réserve électrique fraîche, la charge **native**,
les protections, l'endurance et le GPU restent des exigences indépendantes.

Le 10 novembre, le rapport physique `2c8b1dad…09648e97` a montré l'image OGEN
`5143d907…e36714` intacte sur 968 704 octets, et trois relevés à 4,059–4,078 V,
1,1061–1,168 A, 25 °C. Les captures et la transcription restent dans le dossier
de cette unité sous `state/`, pas dans un profil générique de périphérique.

### Régulation de charge et batterie pleine

Le relevé `36021cb5…0cbd0dea` apporte trois groupes récents et identiques :
REG0B=`3c`, REG04=`59`, REG08=`bc`, REG01=`1b`, REG05=`87`.
La [fiche ETA6963 v1.7](https://www.eta-semi.com/wp-content/uploads/2022/03/ETA6963_V1.7.pdf)
décrit cette identité, la consigne de 4,200 V, l'état de terminaison et Power
Good. Elle spécifie 4,179–4,221 V pour cette consigne (±0,5 %, page 4) ; ce
n'est ni la précision de l'ADC MT6356 ni la tension maximale de la cellule.

`reference_charger.py` reconnaît ces cinq octets ainsi que REG08=`b4` (charge
active), trois fois dans le même état, avec
succès de collecte et un âge inférieur à dix secondes à chaque capture. Une
autre révision, consigne, configuration, source ou erreur reste non qualifiée.
Les captures étant espacées de dix secondes, un même ancien groupe ne suffit
pas. Les erreurs I²C ignorées par le firmware restent une limite de provenance.

La comparaison de l'ADC PMIC à **4,221 V** était incorrecte : cette valeur
décrit la précision de régulation du chargeur, pas celle de l'autre capteur.
Le laboratoire ne soustrait aucun offset et n'invente aucune précision ADC.
Il conserve la mesure brute ; un dépassement de la bande de régulation devient
`reference-adc-above-charger-regulation-band`, accompagné des limites de
précision ADC et de provenance du journal dans les `advisories` du rapport.
Cet avertissement n'est ni une preuve de surtension ni une certification de
l'état de la batterie.

Pour ces états contrôlés, l'admission est limitée à une **image de diagnostic
GPU public de 20 secondes, avec rapport USB et retour automatique Fastboot**.
La durée et les capacités viennent du plan **et de l'image contrôlée**, jamais
d'une option de déblocage. Les essais longs, le stockage, le coffre et les
images permanentes n'héritent pas de cette interprétation. Le chargeur reste
dans sa configuration de référence : aucune écriture de registre, ni changement
de consigne ou de protection n'est introduit pour obtenir l'admission.

Le maintien observé doit être cohérent : Full, USB présent, température
10–40 °C, courant entre −50 et +50 mA et réserve indiquée d'au moins 4,000 V.
En charge active confirmée par REG08=`b4`, il faut l'état logiciel de charge,
un courant de 50 mA à 2 A et une réserve indiquée d'au moins 3,700 V. Cela couvre
la régulation proche de la consigne avec courant décroissant, sans exiger que
la batterie soit déjà Full. Des états différents entre les trois captures
restent non établis ; un journal contradictoire n'est pas ignoré au profit de
l'ancien profil sans journal.
La dispersion maximale reste 100 mV, 300 mA et 2 °C sur les trois relevés.
L'ancienne borne de **plausibilité du transport** de 4,500 V reste un contrôle
de format/capteur ; elle n'est pas une nouvelle consigne, une tolérance ADC ou
une limite sûre de cellule. Les états du contrôleur et la stabilité sont les
éléments de décision, pas l'assimilation d'une tension affichée à une mesure
étalonnée. Un libellé logiciel Good isolé reste insuffisant. Un journal absent,
incomplet, ancien ou contradictoire ne peut pas ouvrir cette voie.

Le contrôle Fastboot frais doit ensuite rester à moins de **100 mV de
l'intervalle réellement observé**, avec sa réserve minimale de 3,7 V et son
retour USB daté. Ce budget de variation est celui déjà appliqué aux relevés de
référence, pas une correction de capteur. Une mesure de 4,230 V n'est donc plus
refusée parce qu'elle dépasse 4,221 V ; un saut incohérent reste refusé. Sans
référence complète et candidat court vérifié, cette voie n'est pas disponible.
La voie historique de charge active **sans journal de contrôleur** garde son
enveloppe et ses exigences.

Cette décision accepte une incertitude métrologique pour un diagnostic court
qui ne reconfigure pas la charge ; elle ne qualifie **ni la recharge native ni
les protections physiques ni une installation permanente**. Ces dernières
restent des exigences indépendantes. L'alternative consistant à débrancher
répétitivement pour franchir un seuil arbitraire ne résout pas cette incertitude
et n'est plus demandée. Les contrôles de secours et de restauration restent
obligatoires avant le test.

Le coût est borné à des comparaisons sur trois captures et deux valeurs pour
le suivi, sans nouvelle I/O ni travail dans le noyau ou la cadence graphique.
Les tests couvrent le cas 4,230 V, les changements d'état, les courants et
températures anormaux, la dérive, les sources altérées/périmées, les capacités
USB/durée falsifiées et le maintien du refus d'installation permanente.
