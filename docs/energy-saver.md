# Économie d’énergie

Le centre de contrôle propose **Économie**, avec le pictogramme monochrome de
feuille. C’est une préférence système distincte des profils Maximum, Équilibré
et Low et du réglage d’accessibilité des animations. L’UI émet une commande
typée ; dans un coffre ouvert, elle attend la transaction et la projection du
service avant de présenter le mode comme actif. Une deuxième demande ne peut
pas inverser un changement encore en attente. Une session temporaire peut
appliquer le mode en mémoire sans prétendre le conserver après redémarrage.

## Quota CPU et échéances

`gen_hal::dispatch::Dispatcher` possède une enveloppe commune de **30 000 µs
pour 100 000 µs** de temps monotone. UI, Background, Resident et Interactive
consomment ce même crédit ; réveiller un contexte ou répéter la commande
d’activation ne renouvelle pas le crédit. Le timer arme aussi la fin du crédit
restant. Une fois épuisé, aucune nouvelle admission ordinaire n’est accordée.
L’UI reprend jusqu’à son point sûr pour vérifier la barrière restrictive puis
se gare sur le véritable contexte `Idle` jusqu’au renouvellement. `Idle` possède
une pile de 16 Kio, précédée d’une garde non mappée de 4 Kio ; les piles des
quatre propriétaires précédents restent identiques. Il ne dessine pas, ne lance
aucun service et n’acquiert jamais de crédit CPU. Le temps passé dans WFI n’est
pas facturé à l’UI. Un ensemble inactif n’ajoute aucun réveil
périodique de quota. Un recul de l’horloge échoue sans accorder du temps neuf.
Le registre et le modèle `Dispatcher`, crédit facultatif compris, mesurent
616 octets sur l’hôte 64 bits, soit 160 de plus pour le registre et le slot
Idle ; leur progression n’alloue aucune mémoire.

Les IRQ sont comptées séparément. Les retraits de sécurité, les couvertures
publiques, la progression BSP déjà engagée et le handoff terminal matériel
gardent leur priorité et leurs délais absolus. Une composition UI déjà entrée
ou une continuation possédant le tas atteint d’abord son point sûr ; elle n’est
pas abandonnée au milieu d’une mutation. Ce retard est compté et devient une
**dette reportée**, y compris à travers plusieurs fenêtres. Par exemple 200 ms
de travail tardivement observé exigent d’attendre jusqu’à 600 ms avant une
nouvelle admission ordinaire. Un dépassement ne disparaît donc pas à chaque
frontière de 100 ms.

Ce mécanisme limite le travail OS admis. Il ne constitue pas un verrouillage
physique de la fréquence, une mesure de consommation ou une garantie de 30 %
du CPU total incluant les IRQ et les interventions de sécurité. Le quota porte
sur CPU0 ; il ne prétend pas répartir une capacité SMP. Ses périodes fixes
permettent un bref regroupement du travail autour d’une frontière : ce n’est
pas un plafond de 30 % sur toute fenêtre glissante arbitraire. `ui stats`
sépare `ordinary_cpu_us` et `deferred_overrun_us` sous `ENERGY_STATS` ; le
changement effectivement projeté produit aussi `ENERGY_POLICY`.

Un BSP déclare ses réservations critiques dans
`Platform::energy_required_reservations`. Le défaut `Unspecified` refuse ce
mode ; une réservation invalide ou des besoins critiques cumulés atteignant
30 % sont également refusés, pour conserver de la place à l’UI et au retrait
des transactions. QEMU et le preview MT6763 déclarent explicitement qu’aucun
propriétaire optionnel radio/audio résident n’est actuellement admis. Leur
maintenance matérielle existante conserve sa voie à échéances indépendantes.
`Dispatcher::install` lie l’installation effective du propriétaire, sa période,
son budget et sa classe critique dans une même mutation bornée. Un propriétaire
critique doit correspondre exactement à l’entrée BSP Resident, Interactive ou
Background ; l’ancienne activation best effort ne peut pas le remplacer.
Une désactivation ne permet pas de réinstaller ce propriétaire et de renouveler
ses crédits. Les réservations best effort des propriétaires installés sont
également comptées pour conserver de la capacité UI ; une nouvelle installation
est refusée si elle dépasserait cette admission pendant Économie. Les besoins
supérieurs à 30 % restent possibles en mode normal,
mais refusent l’activation d’Économie. Les propriétaires critiques conservent
leur quantum déclaré quand l’enveloppe commune est épuisée ; ce travail reste
facturé et sa dette retarde l’admission ordinaire suivante. Un dépassement de
leur réservation propre est également reporté. Cette admission de capacité
n’est pas une preuve de WCET ou d’ordonnançabilité de futurs pilotes matériels.

Tout futur pilote résident doit réviser cette déclaration avant son admission :
on ne peut garantir simultanément un quota de 30 % et 50 % de réservations
critiques. Le service refuse une activation non admise avant son commit ; une
préférence provenant d’un autre BSP n’est pas présentée comme appliquée.

## Présentation

Le plafond de soumission ordinaire devient **30 images/s** sur CPU et GPU.
Les échéances sont arrondies vers le futur ; aucun rendu artificiel n’est ajouté
pour entretenir cette cadence. La prochaine soumission ordinaire reste distante
d’au moins 33 334 µs, même si une itération au repos ou un changement de profil
sépare deux entrées. L’écran verrouillé garde ce plafond pour ses mises à jour
ordinaires. Les couvertures urgentes de verrouillage et de faute
conservent leur priorité. Le mode Maximum emploie temporairement le rendu
Équilibré, qui enlève réfraction, reflets et ombres décoratives ; Low reste Low.
Les mouvements deviennent réduits. La résolution, les clips, les glyphes et les
effacements privés restent identiques à ceux du profil effectif existant.
Quitter Économie restaure le profil et la préférence d’accessibilité précédents.
Les durées de KDF, les politiques d’autorisation et les délais d’authentification
ne dépendent jamais de ce choix.

Le pacer GPU conserve son propriétaire et ses commandes. Le chemin CPU garde
son tampon et ses régions de dommages, avec une échéance de prochaine image.
La nouvelle icône ne crée ni matériau, ni flou, ni tampon supplémentaire.
Les poses publiques de réorganisation des contrôles utilisent des coordonnées
`i16` vérifiées avant conversion, puis un calcul `i32` inchangé au dessin :
**584 octets** pour les métadonnées `Controls`, sous le budget existant. Cela
permet le treizième contrôle sans relever l’assertion de mémoire. Aucun accès
matériel n’est effectué depuis le dessin ou les gestes.

## Persistance et compatibilité

Le transport complet des réglages utilise OGSC v4 lorsque le mode est actif.
Les anciens réglages v1–v3 se lisent avec Économie désactivé. Dans le coffre,
l’enregistrement de base reste OGSC v2 pour préserver les lecteurs précédents ;
l’extension `ogen.system.energy.v1` est authentifiée et chiffrée dans la même
transaction que les autres réglages. Son absence conserve le défaut ancien ;
sa présence corrompue interdit le déverrouillage, sans repli permissif. Un indice
public ne vaut que pour la présentation antérieure à l’ouverture du coffre.
L’extension possède 16 octets clairs et une copie publique de 16 octets, sans
agrandir l’enveloppe de réglages de 64 octets ni changer les paramètres crypto.

Les dispositions du centre de contrôle s’écrivent en OGDP v12, dans les mêmes
4 Kio. Les indices des douze contrôles précédents restent stables. Les versions
v7–v11 ajoutent Économie dans la cellule canonique 7 si elle est libre, sinon
dans la première cellule libre ; les autres positions et trous sont conservés.
Les versions v1–v6 gardent leur ordre compact précédent et ajoutent le contrôle
en fin de grille.
Le contrôle reste déplaçable vers les favoris avec le même propriétaire de
capture et la même géométrie pour le dessin et les appuis.

## Vérification

Les journaux ciblés résident dans `artifacts/energy-*.log` : modèle de quota,
absence de crédit renouvelé par un réveil, dette sur plusieurs fenêtres,
exclusion IRQ, contrat BSP, format et compatibilité, authentification/remontage
du réglage, attente de l’acquittement UI, restauration des préférences et
réorganisation CPU/GPU sans allocation. La composition ARM64 et la cadence
effectivement présentée restent des vérifications distinctes de ces tests hôte.
Aucun de ces contrôles n’utilise un coffre personnel ni ne flashe un appareil.

Le parcours `python3 scripts/smoke_ecosystem.py --gic 3` vérifie sous QEMU la
commande de contrôle, l'acquittement après écriture, le quota configuré et le
plafond de présentation, puis verrouillage/extinction/réveil. Un redémarrage
sur le même volume jetable confirme le réglage authentifié ; sa désactivation
rétablit le profil Maximum choisi auparavant. Le rapport distingue cette
vérification fonctionnelle d'une mesure de FPS ou de consommation matérielle.

## Assistant optionnel

Le bouton d’Accueil reste une activation explicite à l’appui, jamais un
déclenchement d’écoute au démarrage ou à l’arrivée d’une notification. La
préparation ne fournit aucun moteur ni microphone simulé. Sans exécuteur isolé
effectivement admis, la projection reste indisponible et Recherche reste active.

`gen_system::assistant::Executor` exige une tâche utilisateur préemptible ou
un accélérateur dont l’annulation et le drainage sont vérifiés. Un callback Rust
coopératif arbitraire ne suffit pas. Chaque entrée utilise un `WorkLease` non
forgeable et à usage unique, lié au ticket et à une limite CPU d’au plus 5 ms.
L’exécuteur doit armer cette échéance avant l’entrée isolée ; l’horloge cumulative
mesure le CPU réellement exécuté, distinct du temps mural et des interruptions.
Le contrôleur facture ce coût et refuse un dépassement, un recul de compteur ou
un échec d’arrêt privé en retirant sa disponibilité. Sans cet exécuteur admis,
ces contrats ne constituent pas une promesse de préemption du modèle futur.

Le quota de travail est exprimé en millisecondes CPU par seconde et le quantum
en microsecondes. Les appels `Begin`, `Poll` et leurs reprises partagent le même
crédit ; `Cancel` ne le remet pas à zéro. À épuisement, l’exécuteur suspend aussi
la capture, conserve seulement son checkpoint borné et expose une échéance
absolue de reprise au service, sans polling UI. Un changement de consentement,
de ressource, d’époque ou de session arrête le fournisseur avant la prochaine
étape. Les délais de requête restent absolus, même pendant cette suspension.
Le broker existant conserve permissions et confirmation de chaque proposition.

Le raccord passe désormais par `Effect::Assistant(Request)`, la file bornée
existante, `kernel::service::assistant::Assistant`, puis un événement dont l'UI
vérifie exactement la génération, l'époque et la commande. Un refus de mise en
file conserve le choix acquitté et libère l'interface pour réessayer ; une réponse
ancienne n'acquitte jamais une nouvelle requête. Le dispatch des effets est
exhaustif : ajouter un effet impose une décision explicite au compilateur.

Paramètres → Général → Assistant expose l'activation et le choix d'entrée vocale,
ainsi que la disponibilité réelle. `Runtime` enregistre les deux intentions dans
un petit document privé authentifié `OGAP` version 1, de 16 octets avant
chiffrement. L'UI ne publie le nouveau choix qu'après la validation durable. Une
erreur de stockage ferme la session ; un document altéré n'est pas remplacé par
un consentement permissif. Le retrait suit le même chemin durable. Les sessions
temporaires n'héritent pas de ce consentement privé et ne le modifient pas ;
leurs choix éventuels restent volatils. Aucun indice public ne révèle ce réglage
avant le déverrouillage.

Le catalogue commun conserve au plus quatre inscriptions de fournisseur et
leurs besoins versionnés ; le propriétaire noyau ne conserve qu'un exécuteur
actif. Tous les BSP existants renvoient `Budget::UNAVAILABLE` : il n'y a donc
aucun moteur, aucune capture audio et aucune disponibilité inventée. Un futur
adaptateur de confiance devra fournir un véritable `Runner` isolé, une identité
native vérifiée et une admission matérielle. Le budget de ce fournisseur est
l'intersection du budget BSP avec la réservation du propriétaire Background ;
le quota CPU global et sa dette continuent de s'appliquer. Inscrire des besoins
n'ajoute ni réservation ni droit d'utiliser le microphone.

L'activation ne confère aucune autorité implicite : l'identité source doit être
actuelle, issue d'un éditeur encore approuvé, disposer des permissions requises
et satisfaire les contrôles de premier plan du broker. Chaque cible doit
déclarer explicitement son action accessible à l'assistant. Une proposition
modèle reste une donnée inerte, arrêtée avant la demande de confirmation ; aucun
consentement mémorisé de raccourci ne suffit à l'exécuter. Le futur créateur
d'applications utilisera ces mêmes déclarations et confirmations.

Changer de vue hors d'une confirmation déjà arrêtée, retirer une permission,
changer de compte/domaine ou verrouiller annule l'exécution et son éventuelle
proposition. Un échec du contrat d'isolation, du compteur CPU ou de l'arrêt privé
met définitivement le contrôleur en défaut et ferme la session. `Cancel`
conserve la dette CPU mais ne laisse aucune échéance périodique au repos. Un
`Runner` actif expose seulement l'échéance de son travail réellement en attente,
ou attend une interruption de son propriétaire ; aucun timer UI n'est créé.

Les bornes vérifiées sont de 256 octets pour le registre commun, 128 octets pour
les métadonnées UI et 1 Kio pour le propriétaire noyau, hors exécuteur admis.
Les quatre entrées Paramètres ajoutent huit octets d'indices de recherche ; la
borne existante de 512 octets de son propriétaire est conservée. Les tests
couvrent quota et annulation, refus et révocation, corruption, persistance et
retrait, échec d'écriture, session temporaire et réponses obsolètes. Le diagnostic
de développement `ui assistant` expose seulement état, disponibilité, choix
acquittés et nombre de fournisseurs ; il ne contient ni identité, audio,
contenu de proposition ni secret. Une vérification sans moteur attend toujours
`availability=Unavailable`, `providers=0` et `home=false`, y compris après
l'activation persistante des deux choix.
