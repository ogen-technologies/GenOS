# Campagnes et bibliothèque d’images Device Lab

Les [versions système globales](system-releases.md) possèdent une bibliothèque
distincte. Les images d’essai et les retours propres à une unité restent dans
les campagnes décrites ici.

## Ordonnancement durable

`lab_workflow` exécute un graphe de tâches typées au-dessus des propriétaires
existants. Ses reçus immuables sont conservés dans
`state/device-lab/workflows/<id>/`. Son index SQLite est une projection
reconstructible ; supprimer cet index ne supprime ni les reçus ni les admissions.

La v1 est destinée à un opérateur Linux et plusieurs unités. Elle réserve quatre
places hors ligne et deux places USB entre processus, et sérialise les tâches
d’une même unité. Les verrous de transport des BSP restent acquis par leurs
propriétaires. Elle ne parallélise pas des écritures vers une même tablette et
ne suppose pas l’indépendance électrique ou radio de deux appareils. Une campagne
qui partage ces ressources doit exprimer leur ordre dans le graphe.

Un plan contient au maximum 128 tâches et 32 dépendances par tâche. Chaque tâche
explique son utilité. Les actions enregistrées sont `campaign.refresh`,
`campaign.prepare`, `campaign.collect`, `campaign.native`, `campaign.reconcile`
et `operator.observe`. Aucun manifeste ne peut fournir une commande, un module
Python ou une adresse de registre. Exemple de préparation hors ligne :

```json
{"schema":1,"tasks":[
  {"id":"inventory","action":"campaign.refresh","depends_on":[],
   "campaign":"state/devices/CARTE/units/UNITE/campaigns/CAMPAGNE/campaign.json",
   "reason":"Réutiliser les captures disponibles et identifier les lacunes"},
  {"id":"checks","action":"campaign.prepare","depends_on":["inventory"],
   "campaign":"state/devices/CARTE/units/UNITE/campaigns/CAMPAGNE/campaign.json",
   "reason":"Vérifier le candidat compilé et réserver ses références"}
]}
```

Remplacer les chemins par ceux de campagnes existantes, puis :

```sh
python3 tools/device-lab/main.py workflow create --tasks "$TASK_PLAN"
python3 tools/device-lab/main.py workflow run --workflow "$WORKFLOW"
python3 tools/device-lab/main.py workflow status --workflow "$WORKFLOW"
python3 tools/device-lab/main.py workflow reindex
```

Les tâches USB nécessitent en plus `--device-actions` et un `--serial` pour
chaque unité sélectionnée. Une tâche `operator.observe` attend une réponse
explicite via `workflow observe --workflow ... --task ... --observation ...`.
Cette réponse ne certifie aucune qualification. Une tâche commencée sans résultat
durable devient `needs-reconciliation` ; `workflow reconcile` consulte le journal
du propriétaire et ne rejoue jamais l’écriture. Un échec reste un échec, même si
la restauration qui le suit réussit.

Le workbench affiche les dépendances et les états structurés des workflows liés
à l’unité. La création et l’exécution des graphes restent en CLI. Ses propres
opérations passent par un superviseur détaché et des manifestes privés : fermer
la page ou le serveur HTTP ne détruit pas leur suivi. Au redémarrage, un reçu
incertain bloque les nouvelles mutations jusqu’à réconciliation. Les phases
exposées par le journal Recovery remplacent l’interprétation de lignes de logs
pour ces travaux durables ; les anciens dossiers restent lisibles.

Un inventaire ultérieur ne masque pas un travail incertain. Pour fermer un
acquittement perdu, utiliser `jobs status --job "$JOB"`, puis
`jobs reconcile --job "$JOB"`. Le second ne lance aucun processus : une opération
en lecture seule est enregistrée comme interrompue. La classification vérifie la
commande et ses options : une étiquette « inventaire » ou « collecte » ne peut
pas masquer une écriture. Les options dupliquées et les sélecteurs d’une autre
unité sont refusés.

Pour un essai physique, `owner-binding.json` lie immuablement le travail,
l’unité, la carte, le type et le chemin du journal. La projection de progression
ne peut pas remplacer ce propriétaire. La réconciliation prend aussi le verrou
de l’unité et appelle uniquement l’inspecteur hors ligne enregistré dans son BSP.
Sur MT6763, il couvre les diagnostics Recovery, leurs reprises et les aperçus
BOOT : empreintes BOOT/Recovery exactes, restauration terminée, unité identique
et filiation de reprise sans cycle, limitée à seize journaux. Il n’exécute ni
commande USB ni nouvelle admission. Les preuves sont archivées avec le reçu ;
une modification ultérieure du journal actif ne réécrit pas cette décision.

Le résultat de l’essai reste inconnu, jamais réussi par déduction. Les anciens
journaux sans liaison d’unité ou les autres familles de propriétaires restent
lisibles, mais ne sont pas fermés automatiquement par ce nouveau chemin. Leur
propriétaire doit traiter la reprise ; ajouter un BSP demande un inspecteur
revu dans `lab_adapters`, jamais une commande fournie par un manifeste.

Le laboratoire conserve un **dossier par carte et par unité**. Une campagne relie
l’inventaire complet, les diagnostics reçus, l’image candidate et le journal de
retour. Elle utilise les [admissions existantes](device-safety.md) ; aucun balayage
aveugle de registres ou de partitions n’est exécuté. Une carte inconnue conserve
ses informations manquantes et ses tests non implémentés.

## Organisation et propriétaires

```text
kernel/, crates/, user/                      OS commun
devices/support/lab_campaign.py              orchestration hôte et états de reprise
devices/support/lab_repository.py            fichiers bornés, références et verrous
devices/support/lab_checks.py                contrôles exacts et cache hors ligne
devices/support/lab_images.py                archivage et intégrité des images
devices/<carte>/campaign.py                  décodeur propre à la carte, si enregistré
state/devices/<carte>/units/<SHA-unité>/campaigns/<id>/
  campaign.json                             entrées, opération et rapport courant
  reports/<révision>.json                    analyses immuables datées
  operations/<id>/                          collecte, contrôles, plan, résultat
state/devices/<carte>/images/manifests/       catalogue de cette carte
state/devices/<carte>/check-cache/            contrôles hors ligne réutilisables
state/image-library/blobs/<SHA-image>        un exemplaire des octets identiques
```

Les journaux d’installation, originaux et preuves existants restent à leur place.
Le dossier les référence ; il ne réécrit pas leur histoire. L’unité est sélectionnée
par le SHA-256 du sélecteur USB explicite. Cette empreinte évite d’afficher le numéro
de série ; elle n’authentifie pas le matériel. Le nom commercial ne suffit pas.

## Démarrer sur un nouvel appareil

Choisir un identifiant de recherche stable, même sans BSP existant :

```sh
python3 tools/device-lab/main.py campaign create \
  --device "$DEVICE_ID" --serial "$DEVICE_SERIAL" --goal full-port
```

Conserver le chemin `campaign` retourné dans `CAMPAIGN`. La création est hors
ligne ; une collecte doit être demandée séparément :

```sh
python3 tools/device-lab/main.py campaign run --campaign "$CAMPAIGN" \
  --step collect --serial "$DEVICE_SERIAL" --summary
python3 tools/device-lab/main.py campaign status --campaign "$CAMPAIGN" --summary
```

`collect` appelle une fois le collecteur complet existant, sans redémarrage.
ADB groupe les lectures et conserve le DTB, la configuration noyau et la cohérence
du démarrage. Fastboot fournit seulement ses valeurs accessibles. Sans ces transports,
utiliser `inspect --usb-path` puis attacher sa capture passive. Aucun protocole
constructeur inconnu n’est essayé.

Les treize domaines restent présents avec leurs 90 contrats de tests natifs
actuels, leurs dépendances et les pilotes absents. Les champs inaccessibles ou
tronqués restent visibles. Les captures sont fusionnées dans l’ordre de leur date,
en conservant la provenance des champs. Des identités contradictoires empêchent
de considérer le résultat fusionné comme utilisable.

```sh
python3 tools/device-lab/main.py campaign attach --campaign "$CAMPAIGN" \
  --bundle "$SURVEY_CAPTURE" --summary
python3 tools/device-lab/main.py campaign refresh --campaign "$CAMPAIGN" --summary
```

Une capture historique attachée manuellement porte l’association
`operator-selected-existing-capture` ; elle ne devient pas une identité mesurée
sur USB. `status` consulte un instantané. `refresh` relit les sources locales et
publie une nouvelle révision, sans contacter l’appareil.

## Préparer puis exécuter un diagnostic connu

La carte fournit un `Adapter.campaign_inspector` revu et enregistré dans le code.
Ce décodeur hors ligne vérifie unité, image, métadonnées, journal, retour réservé
et rapports bruts. Un JSON ne peut enregistrer ni programme ni adresse matérielle.

Lorsqu'un rapport brut valide couvre déjà toutes les mesures du candidat exact,
`next_actions` propose de passer au pilote suivant ou à la qualification système.
La même session et la même empreinte d'image sont exigées : un échec plus récent,
une autre image ou une session étrangère ne peuvent supprimer un essai nécessaire.
Cette réutilisation historique n'accorde aucune admission permanente.

```sh
python3 tools/device-lab/main.py campaign attach --campaign "$CAMPAIGN" \
  --plan "$PROBE_PLAN" --reference-observation "$REFERENCE_RESULT" --summary
python3 tools/device-lab/main.py campaign run --campaign "$CAMPAIGN" \
  --step prepare --summary
```

La préparation vérifie le candidat produit par l’adaptateur natif, crée un nouveau
plan lié aux contrôles et archive les octets de l’image et du retour réservé, si
le décodeur en expose un. Elle ne compile pas un pilote inventé depuis l’inventaire
et ne modifie pas la tablette.

### Dépendances des contrôles

La clé du cache hors ligne utilise désormais la fermeture des imports Python
du vérificateur enregistré, plus tous les fichiers de données déclarés par son
adaptateur. Modifier la présentation du workbench n’invalide donc pas un contrôle
qui n’en dépend pas. Un import dynamique non résolu conserve le repli prudent
sur l’ensemble des sources. Les changements d’image, de firmware, d’originaux,
de contrôles ou de dépendances restent invalidants.

La résolution ne charge ni n’exécute les modules examinés. Un cache mémoire de
huit graphes évite de reparcourir leurs AST : sa clé couvre les octets de toutes
les sources candidates, pas uniquement leur date. Les limites sont 1 024 sources,
2 Mio par fichier et 32 Mio au total. Les reçus persistants continuent de lier les
empreintes complètes ; ce cache mémoire n’est jamais une preuve matérielle.

Le cache s’applique **uniquement aux contrôles hors ligne**. Sa clé couvre image,
métadonnées, originaux, liste complète des contrôles, sources des outils, exécutable
Python et environnement pertinent. Un changement impose les vrais contrôles.
Un résultat incomplet, altéré ou modifié pendant sa vérification est refusé.
Les dates des mesures physiques ne sont jamais renouvelées par le cache.
La même option est disponible via `verify --reuse`.

Quand l’appareil est disponible, le lancement reste explicite :

```sh
python3 tools/device-lab/main.py campaign run --campaign "$CAMPAIGN" \
  --step native --serial "$DEVICE_SERIAL" --summary
```

Cette commande est limitée aux diagnostics `owned-probe` enregistrés. Si l'adaptateur
déclare `refresh_identity_before_native`, elle relit d'abord l'identité avec son
action `identify` existante, sans redémarrage ni écriture sur l'appareil. Cela
évite qu'une liaison d'identité périmée après une correction des outils invalide
toute la qualification. L'observation réelle remplace l'ancienne ; aucune date
n'est rajeunie artificiellement. Une erreur arrête l'action sans relance.
Les commandes hors ligne ne déclenchent jamais cette collecte USB.
Elle appelle ensuite la qualification locale, puis le lanceur habituel qui contrôle de nouveau l’admission,
réserve le retour et possède le verrou USB. Elle n’invoque pas Fastboot directement.
L'admission est aussi évaluée avant l'appel du lanceur : collecter des preuves
locales ne signifie pas qu'elles satisfont toutes les exigences. Un refus à ce
stade termine l'action sans prétendre qu'un essai matériel a commencé.
Le journal de maintenance doit être clos et les prérequis électriques et de transport
de la carte restent actifs. Le navigateur n’expose pas ce lancement natif.

Une image peut regrouper plusieurs contrôles compatibles dans une session : le dossier
montre leur portée avant le lancement. Il ne mélange pas des diagnostics qui n’ont
pas été conçus pour partager mémoire et état matériel. L’intégration d’un pilote reste
nécessaire avant de pouvoir mesurer une capacité nouvelle.

## Reprise après interruption

L’intention est synchronisée sur disque avant l’action. Un verrou interdit deux
opérations concurrentes sur une campagne. Une action native incertaine n’est jamais
répétée automatiquement :

```sh
python3 tools/device-lab/main.py campaign reconcile --campaign "$CAMPAIGN" --summary
```

Pour un appel natif commencé, la réconciliation exige une **nouvelle tentative**,
le rapport de l’image/session exactes et le retour enregistré par le propriétaire.
Un ancien succès ne suffit pas. Si une restauration reste nécessaire, utiliser le
journal et la commande du BSP existants. La collecte et le retour peuvent être
terminés alors que le diagnostic lui-même a échoué : ces états restent distincts.

Un processus terminé avant toute écriture dispose d'un autre chemin de reprise,
sans transfert ni redémarrage. Le décodeur de carte doit prouver que son journal
d'intention n'a pas été atteint ; une phase « restauré » ou un rapport absent
ne suffit pas. Le lanceur conserve désormais l'empreinte du journal avant appel.
Pour les anciens appels T40, seuls un journal et ses événements antérieurs à
l'appel, avec les mêmes tentatives, permettent cette preuve. La réconciliation
exige aussi le résultat d'échec enregistré du processus et le verrou exclusif
de l'unité, avec `--serial`. Un appel encore actif, perdu, ayant touché le journal
ou laissé une restitution nécessaire reste bloqué. Cela ne marque aucun test
matériel réussi et ne déclenche aucun réessai ; l'admission reste obligatoire.

Si le processus s'est terminé après restauration mais sans rapport exploitable,
la carte peut fournir une preuve distincte de **restauration relue** :

```sh
python3 tools/device-lab/main.py campaign reconcile --campaign "$CAMPAIGN" \
  --serial "$DEVICE_SERIAL" --reference-observation "$READBACK_RESULT" --summary
```

Ce chemin exige la nouvelle tentative exacte, le résultat d'échec du processus,
le retour enregistré, aucune restitution en attente, le verrou de l'unité et
une relecture indépendante des octets de retour postérieure à la restauration.
Il clôt l'opération comme `restored-without-native-report`, sans succès matériel
ni nouvelle écriture. Une mesure absente reste non résolue ; les anciens succès
ne la masquent pas. Une capture USB conservée peut d'abord être décodée hors
ligne par l'adaptateur, ce qui évite de perdre les mesures lors d'une panne du
lecteur hôte. La réconciliation n'est jamais une admission pour le prochain essai.

Les rapports USB gelés sont relus avec le même validateur que leur réception : taille,
CRC, format et unicité de session. Le décodeur recalcule les résultats depuis les
enregistrements bruts, sans croire les champs dérivés `passed`. Ceux-ci restent des
**résultats historiques sur leurs images respectives**, distincts de la qualification
du candidat et de l’accélération dans l’OS installé.

La campagne conserve les liaisons brutes des tentatives et leurs empreintes de
rapport, même après rotation de l’historique court du journal d’installation.
Elle continue de les revalider hors ligne ; elle ne recopie pas un ancien booléen
de réussite. Une tentative existante ne peut pas changer d’image ou de session.

## Bibliothèque d’images

```sh
python3 tools/device-lab/main.py images add-build --device "$DEVICE_ID" \
  --variant "$VARIANT" --screen "$SCREEN"
python3 tools/device-lab/main.py images add-probe --device "$DEVICE_ID" --plan "$PROBE_PLAN"
python3 tools/device-lab/main.py images list --device "$DEVICE_ID" --unit "$UNIT_SHA256"
python3 tools/device-lab/main.py images verify --device "$DEVICE_ID" \
  --id "$IMAGE_MANIFEST_SHA256" --unit "$UNIT_SHA256"
```

`add-build` exige un manifeste compatible avec la recette : version OGEN, BSP,
variante, format et affichage. Une ancienne image incompatible doit être reconstruite.
`add-probe` exige le décodeur et le plan lié à l’unité. Le catalogue distingue OS,
diagnostics et retours réservés, avec leur portée carte/unité.

Le stockage copie par blocs de 64 Kio, vérifie les octets et la stabilité de la source,
puis publie un blob immuable. Aucun lien dur ne le relie au cache de compilation.
Des manifestes partageant une image identique partagent un seul blob ; une compilation
ultérieure ne modifie pas l’archive. Les métadonnées et leur provenance sont conservées
sans ajouter rétroactivement une attestation ou révision de sources à un ancien build.

La liste regroupe les préparations identiques par carte, unité, usage, variante,
version et empreinte binaire. Elle conserve les identifiants de tous leurs manifestes
de provenance ; une nouvelle préparation n’est pas affichée comme une nouvelle image.

`verify` vérifie l’intégrité indépendamment des fichiers de travail éventuellement
déplacés. Il ne qualifie pas un déploiement et ne contourne pas les validations de
version, de sécurité ou de compatibilité du stockage. La bibliothèque n’est pas un
registre OTA signé ni un installateur.

## Atelier et bornes

L’atelier `serve --device … --serial …` affiche le dernier dossier de cette unité,
sa couverture, ses résultats historiques, le travail restant et jusqu’à 24 images
récentes. Ses boutons créent, réanalysent, préparent et réconcilient les données
locales. Le bouton d’inventaire rattache sa collecte au dossier. Lire la page ne
relance ni mesure ni qualification.

Bornes : 64 campagnes par unité, 16 captures et 128 tentatives par campagne,
configuration de 256 Kio, 255 rapports de 2 Mio,
128 reçus de contrôles hors ligne par carte, 256 manifestes d’images par carte,
512 blobs de 128 Mio au maximum et 4 Gio cumulés dans la bibliothèque. L’archivage
réserve 256 Mio libres. Aucun nettoyage automatique ne supprime image de retour ou
preuve. Les captures complètes réutilisent le stockage dédupliqué existant.

Les tests hôte couvrent relecture hors USB, mélange d’unités, corruptions, changements
de sources, conflits d’identité, budgets, interruptions et ordre admission/exécution.
Les tests du BSP couvrent le décodage historique. Ils ne remplacent pas les prochaines
mesures sur matériel.
