# Sécurité : garanties actuelles et limites

## Frontière de confiance

Le code intégré, le compilateur, QEMU et sa machine hôte sont de confiance pour ces essais. Sans disque attaché, la démonstration possède des entrées administrateur non authentifiées. Avec `GEN_OS_DISK`, le propriétaire ouvre un profil chiffré par phrase secrète dans l’UI de confiance ; la console série ne peut ni déverrouiller ni accorder de droits. Un profil invalide n’est jamais remplacé par une session temporaire.

Les services et pilotes vivent dans le noyau. Une compromission d'EL1 peut contourner le moniteur, modifier les tables de pages ou désactiver la MMU. Les programmes de démonstration s'exécutent en EL0 avec des mémoires physiques privées : leurs accès passent par des syscalls contrôlés. L'identité est fixée par le superviseur et ne peut être fournie dans les arguments. Les applications externes utilisent un paquet signé et une approbation explicite de leur éditeur. La signature ne confère aucun droit. Cette isolation est exercée dans QEMU et n'est pas une certification de sécurité pour du code hostile en production.

## Propriétés exercées par les tests

Studio conserve une frontière supplémentaire entre document, programme signé et
autorité d'exécution. Une formule validée n'est ni du JavaScript ni du code Rust
fourni par un projet. Les opérations réseau ont une portée d'instance et de
révision ; une mutation attend une revue de destination. Les identifiants sont
saisis dans une vue système protégée et conservés dans des objets Gen-Cypher
scopés. Ils ne sont inclus ni dans le programme, ni dans son paquet, ni dans les
prompts de l'assistant. L'aperçu Studio et chaque application installée ont des
espaces distincts, sans copie implicite des secrets lors de la construction.

Une réponse de modèle est une proposition non fiable. L'orchestrateur valide
son schéma, ses budgets, ses références et son contexte ; seul le reçu du
propriétaire d'une opération peut constater son exécution. Les contextes et
revues retirés, les réponses tardives et les écritures incertaines ne sont pas
rejoués. La qualification des modèles inclut donc le résultat métier et les
ressources réelles, au-delà de la seule validité du JSON. Voir les contrats de
[Studio](native-studio.md), des [connecteurs](project-connectors.md) et de
l'[assistant](assistant-orchestration.md).

| Propriété | Vérification |
| --- | --- |
| Refus initial | Toutes les combinaisons identité/ressource |
| Usage unique | Plusieurs handles concurrents ne multiplient pas le budget |
| Identité | Un handle d'un autre sujet est refusé |
| Durée | Refus à l'instant exact d'expiration et après |
| Révocation | Ancien handle refusé après changement de règle, verrou ou coupure, même après réautorisation ; provenance des lectures système conservée sans accorder de lease |
| Premier plan | Refus en arrière-plan et invalidation des handles lors des transitions |
| Horloge | Recul détecté, fermeture des accès, déverrouillage refusé ; publications locales reliées au même moniteur |
| Partage | Droit de partage + destinataire + catégorie + échéance ; refus de la voie générique |
| Entrée console | Ligne trop longue ou caractère de contrôle : rejet de toute la ligne |
| Mémoire des images | Dimensions et bornes vérifiées ; pixels de garde préservés |
| Interactions UI | Appui et relâchement sur la même action ; annulation après glissement, rapport perdu ou coordonnées hors écran ; aucun clic ni raccourci clavier à travers un panneau modal |
| Présentation | Lecture seule des permissions, aucune autorisation optimiste ; cache de flou invalidé après changement de politique |
| Protection ARM | Véritables exceptions de permission/translation dans les images de test QEMU |
| Isolation EL0 | Lecture/écriture du noyau, MMIO, exécution de pile, page de garde et alias physique d'une autre application refusés |
| Appels système | Pointeurs hors plage, débordements et écriture dans les constantes refusés ; pas de syscall administrateur |
| Disponibilité | Une application en boucle infinie est arrêtée par l'interruption timer, le superviseur continue |
| Identité et données | Usurpation refusée, mémoire privée conservée entre changements, droits revérifiés par les services |
| Métadonnées | Taille d'un message et occupation d'une boîte masquées avant contrôle des droits ; buffer insuffisant sans consommation du droit à usage unique |
| Publications locales | Consentement par champ, propriétaire dérivé de la tâche EL0, enveloppe GDS/1 bornée, expiration indépendante, verrouillage et révocation ; stockage brut non exposé aux vues |
| Widgets et cloud | Plans validés de façon atomique, valeurs confinées à leur carte, aucun droit accordé par un plan et aucun fournisseur externe appelé en mode local |
| Intégration | Démarrage, surfaces 480 × 800 / 800 × 1280, clavier, pointeur absolu, permissions graphiques, console et exécution EL0 sur GICv2/GICv3 |

Un accès à un périphérique absent reste indisponible après autorisation. Le projet n'affirme pas couper physiquement le GPS, la caméra, le microphone ou le modem d'une tablette. Les coupures actuelles agissent sur le moniteur logiciel des services intégrés.

## Ce qui n'est pas garanti

- Authenticité de l'image au démarrage, chaîne de confiance matérielle, anti-retour arrière et mises à jour signées.
- Isolation des services/pilotes EL1, ordonnanceur général, confinement complet d'applications tierces, protection contre un noyau ou un pilote compromis.
- Effacement physique de toutes les anciennes copies mémoire, protection contre extraction de RAM ou noyau/hôte compromis ; le chiffrement local ne résout pas ces menaces.
- Contrôle effectif des capteurs/radios, arrêt des flux en cours et suppression des buffers d'un pilote physique.
- Pare-feu global par destination, isolation du modem, SMMU/IOMMU, limitation d'un périphérique DMA compromis. Les canaux UDP résidents vérifient leur pair fixé, sans constituer un pare-feu pour tous les chemins réseau.
- Journal d'audit des politiques persistant, authentifié ou inviolable : cet audit reste un anneau RAM de 128 événements avec compteur des écrasements. Il est distinct du journal privé chiffré des communications décrit ci-dessous.
- Protection contre les canaux auxiliaires, attaques physiques et firmwares propriétaires du matériel.

`panic` vide les structures applicatives accessibles et révoque les droits. Il ne promet pas d'effacer toutes les traces d'un contenu dans la pile, les registres ou les caches. Les boîtes de réception sont accessibles uniquement après vérification du droit de lecture ; leur contenu n'entre pas dans le journal des politiques.

## Conditions pour une version destinée à un utilisateur

Le portage devra établir une chaîne d'amorçage contrôlée sur un modèle précis, un affichage et une entrée de confiance, une authentification adossée au matériel, l’isolation des services, une horloge monotone fiable et des pilotes dont chaque opération passe par les droits appropriés. Les sessions longues devront être fermées à la révocation, au verrouillage et à l'expiration, avec retrait des accès DMA et gestion des buffers déjà produits.

Gen-Cypher 7 constitue le socle de chiffrement et de signature ; son port et son intégration sont décrits [ici](gen-cypher.md). Un audit indépendant de l’ensemble reste nécessaire avant production. Écrire en Rust réduit certaines classes d'erreurs ; cela ne rend pas une cryptographie improvisée ni un OS automatiquement sûr. Ce dépôt n'inclut volontairement aucun chiffrement factice ou « secure boot » réduit à une somme de contrôle.

Les [publications locales des widgets](data-contracts.md) ont un consentement indépendant du partage vers un autre destinataire. Un plan issu d’un futur assistant ne pourra pas autoriser ses propres sources. Le mode cloud facultatif ne constitue pas une authentification et ne déclenche aucun export implicite. Les consentements des champs natifs sont chiffrés avec le registre ; les valeurs publiées restent en RAM. Le choix local/cloud est restauré comme préférence, jamais comme preuve de connexion.

## Persistance et chiffrement

Les tests couvrent phrase incorrecte, AAD/propriétaire/objet incorrects, récupération hors ligne, signatures modifiées, CBOR non canonique, ELF invalide, installation sans approbation, retour de version, révocation d’éditeur, génération d’instance périmée, désinstallation, consentements persistants et coupures pendant un commit. Les tests réseau refusent chaîne/nom/date invalides, faux certificat intermédiaire, réponses tronquées, tailles excessives et encodages HTTP non admis.

Une ancienne image complète du disque reste rejouable sans compteur matériel anti-retour arrière. Les répertoires du magasin bloc sont hachés mais leur authenticité n’est pas ancrée dans du matériel ; les contenus privés sont authentifiés par Gen-Cypher. Une désinstallation est logique. L’arrêt d’urgence ferme immédiatement les accès ; s’il intervient déjà verrouillé, sa persistance attend le prochain déverrouillage réussi et ce marqueur d’attente est volatil en cas de coupure préalable. Les erreurs d’écriture entraînent une fermeture de session.

Les opérations crypto et bloc restent synchrones dans Background, que le timer
peut préempter, y compris durant les syscalls historiques qui accèdent au coffre.
Les nouvelles admissions téléphonie et la recherche d'une demande en attente
n'effectuent ni I/O, ni crypto, ni allocation dans le SVC. Le service prépare
leur cache et exécute leur travail hors du dessin et des gestes.

Une perte interne du coffre (erreur de stockage ou recul de l'horloge validée)
déclenche aussi le retrait de la session par le superviseur. Les époques d'accès
et d'affichage avancent avant le nettoyage : les anciennes projections deviennent
inacceptables. Les instances EL0, saisies, notifications privées et admissions
radio/réseau sont retirées ; le snapshot suivant porte la politique verrouillée.
Le contrôle a lieu entre les propriétaires de services, avant une nouvelle
progression réseau, et avant toute publication. Un verrouillage ordinaire peut
conserver la réception scellée déjà admise ; une faute retire également cette
admission, sans essayer d'écrire dans un magasin devenu indisponible.

Cette annonce publie aussi une barrière de verrouillage indépendante de la file
d'événements. Le client retire sa copie de la politique et les saisies même si
le service est préempté avant son nettoyage. Le compositeur lie chaque préparation
à la projection effectivement reçue et à l'époque graphique capturée avant le
rendu ; il revérifie ce lien après composition et soumission. Une époque nouvelle
ne peut donc pas estampiller les pixels d'une ancienne projection. Un événement
`Unlocked` isolé ne suffit pas : après cette faute, la reprise attend le snapshot
déverrouillé exact d'une époque ultérieure, émis après authentification réussie.

En attendant cette projection, le GPU enregistre une couverture publique sans
lire l'ancien Shell, après l'effacement ordonné des surfaces privées et de
l'atlas vectoriel retiré. Le CPU efface immédiatement ses caches privés et son
image logique ; il attend le lecteur du framebuffer avant de soumettre la
couverture. Une image déjà remise au périphérique ne peut pas être rappelée.
L'extinction matérielle est demandée lorsque disponible, puis vérifiée au retour
des opérations de présentation ; ce contrat ne garantit pas une extinction
physique instantanée sur tous les BSP. Aucune garde IRQ ne couvre le rendu ou
une attente de périphérique, aucun reset GPU n'est utilisé pour une révocation.

Sur x86-64, le contexte UI de CPU0 peut emprunter les 16 registres XMM
pendant un rendu SSE2 entier. Toute interruption les sauvegarde dans une zone
superviseur dédiée de 256 octets, les efface et rétablit les restrictions de
CR0 avant la distribution. Seul le cadre de retour noyau interrompu peut les
récupérer. La restauration efface la sauvegarde et la fin du rendu efface les
registres. Une interruption imbriquée préserve le propriétaire initial. Le
test QEMU `device-deadline-selftest` vérifie leur restitution après une
interruption APIC réelle.

`smoke_telephony_el0.py` vérifie ces frontières avec le Runtime, la politique,
le client et l'UI réels, avant le nettoyage et sans événement de snapshot.
Il ne mesure pas les pixels effectivement présentés par le matériel. Les tests
hôte distincts vérifient les effacements CPU, l'ordre des commandes de couverture
GPU et le refus d'une liste de commandes tronquée. Tous les essais utilisent un
disque jetable marqué ; un disque sans la sentinelle exacte est refusé sans
écriture.

Le dispatcher possède quatre contextes CPU0 avec piles séparées ; Resident et
Interactive sont optionnels et n'exécutent aucun travail avant installation et
réveil explicites. Leurs deux piles et gardes coûtent 776 Kio supplémentaires.
Les services restent à EL1 : cette séparation n'est pas une isolation matérielle,
un ordonnancement multicœur ou une garantie de latence des pilotes. Voir
[propriété et budgets](connectivity-scheduling.md).

Une intention restrictive avance immédiatement l'époque atomique d'accès. Si elle retire des contenus privés, elle avance aussi l'époque graphique et retire immédiatement les contenus de l'UI et les saisies, tout en conservant ouvert le panneau d'administration. Les commandes ordinaires et résultats de l'ancienne époque sont rejetés ; les restrictions prioritaires restent traitées. Le coffre vérifie l'annulation à ses frontières d'accès et après le KDF. Une tâche EL0 suspendue est arrêtée avant reprise ou retour de syscall ; le transport réseau vérifie l'époque avant publication d'un paquet. Un paquet déjà remis au périphérique ne peut pas être rappelé.

Le verrouillage masque immédiatement les vues privées. Un calcul crypto déjà engagé termine sa section bornée, puis ses clés et pages applicatives sont effacées ; le noyau n'abandonne jamais une pile Rust au milieu d'une transaction. Une transaction ayant déjà franchi son point de commit peut avoir abouti ; son ancien résultat UI ne peut pas restaurer un droit ou déverrouiller la session. Les permissions persistantes ne sont confirmées qu'après leur commit. Les copies de données dans les snapshots et les scènes rejetées sont nettoyées à leur destruction.

Une commande prioritaire lie son port de résultats et ses contrôles d'accès à
la même époque au début de son exécution, sous une courte garde IRQ. Sa date
de mise en file ne peut pas provoquer une fermeture tardive du coffre. Si un
contrôle de ressource jamais délivrée interrompt un autre contrôle administratif,
la transaction engagée termine son déroulement borné ; ses résultats périmés
sont rejetés et la commande prioritaire suivante publie l'état courant. Cette
exception exige une époque graphique inchangée, aucune urgence et une session
encore ouverte côté politique et runtime. Authentification, travail applicatif,
permissions, verrouillage, faute et saturation conservent la fermeture
conservatrice. Aucun résultat périmé ne peut rouvrir une session.

Les ressources graphiques appartiennent uniquement au compositeur de confiance : aucun accès GPU direct dans l'ABI applicative. Une nouvelle époque invalide les caches privés ; les sorties, couches et fonds privés sont effacés dans le flux GPU avant la nouvelle composition. La profondeur est limitée à deux images en cours. Une erreur de file ou un dépassement de délai remet le périphérique à zéro, bloque les nouvelles interactions graphiques et demande la fermeture du coffre. Le VMM et le GPU de l'hôte restent dans la base de confiance de la cible QEMU.

L'époque graphique combine les intentions de retrait de pixels du service et
la révision privée possédée par `Policy`, distincte du journal d'audit. Les
changements de premier plan révoquent toujours les handles ; ils ne retirent pas
les aperçus déjà confiés au compositeur. Verrouillage, retrait des droits,
expiration observée, désinstallation et faute retirent les anciennes sorties
avant leur effacement. Les mutations de politique sous verrou peuvent conserver
le seul écran public. Le runtime restaure les règles sous ce verrou et ne publie
le déverrouillage qu'après validation authentifiée complète. Voir le
[contrat de présentation](native-graphics.md#contenu-révocation-et-présentation).

Le moniteur conserve un bit par ressource dont une lease ou une lecture système
a déjà été enregistrée
(`u32`, quatre octets hors alignement, borne statique sur le nombre de ressources).
Un refus ne positionne pas ce bit ; une copie de politique le conserve. Il n'est
jamais remis à zéro lors d'un changement de premier plan, d'une coupure ou d'un
réarmement. Le superviseur appelle `Policy::note_system_read` avant de publier
une projection privée sans lease applicative, après ses propres contrôles
d'autorité, de scope et de temps. Cette API refuse verrouillage et coupure,
ne crée ni droit ni lease et ne consomme aucun budget d'usage. La provenance doit
être publiée avant les données afin qu'une intention de coupure concurrente
retire aussi les pixels qui n'ont jamais transité par une application.
Couper une ressource jamais délivrée annule toujours les opérations
et interdit les accès, mais ne révoque aucun pixel issu de cette ressource.
Le service reste conservateur dès qu'un bit est présent, même lors d'un
réarmement : sa projection peut être en retard sur le propriétaire des droits.
Les permissions administratives, les fautes et le verrouillage restent
révocatoires. Le compteur graphique atomique distinct coûte huit octets ; il
ne modifie ni les files ni les délais et son épuisement arrête le noyau.

Afficher le menu public d'alimentation n'est plus une demande de fermeture du
coffre. Une session déjà authentifiée reste ouverte sous cette couverture ;
les vues privées et leurs saisies sont retirées de la présentation. L'annulation
revient à l'accueil, et le verrouillage automatique reste actif. Un défi ou une
authentification en cours est toujours annulé par une intention restrictive.
Confirmer l'arrêt/redémarrage, choisir la veille ou verrouiller explicitement
ferme la session selon le protocole existant. Une annulation depuis l'écran
verrouillé ne déverrouille jamais le coffre.

Le retour visuel du schéma ne détient aucune autorité d’authentification. La
requête part au relâchement ; le tracé est effacé avant le loader, qui utilise
toujours les neuf points publics. Seul l’acquittement du service autorise la
coche et l’arrivée sur la session. Refus, saisie trop courte, annulation,
veille et transfert vers un autre écran système retirent le contenu sensible
selon les règles existantes. Les images après soumission sont comparées pour
deux schémas et longueurs différents ; aucune surface privée n’est conservée
pour l’animation. Les durées visuelles ne changent ni KDF ni délai de tentative.

Les tags de widgets appartiennent aux préférences locales chiffrées. Ils ne contiennent aucune valeur de publication et ne changent aucun consentement. La recherche par tags est exclusivement locale ; ses références sont liées au contexte, à la génération de saisie et à la révision Desktop. Une suggestion périmée ne peut pas activer une autre étiquette. Le brouillon est effacé à la sortie de son propriétaire, à la révocation ou au verrouillage ; le nettoyeur central réinitialise également le clavier. Les préférences déjà validées sont conservées. Aucun index de mots externe ni historique supplémentaire n’est créé ; les diagnostics du modèle exposent seulement le nombre de tags.

## Frontières des connexions et communications

Les [propriétaires de connexion](../crates/connectivity/README.md) et de
[téléphonie](../crates/telephony/README.md) vérifient identités, générations,
délais et événements avant publication. L'UI reçoit des projections ; ni une
autorisation ni une commande acceptée ne prouvent l'état matériel. Les BSP
QEMU et MT6763 core-preview déclarent les nouveaux adaptateurs Wi-Fi, Bluetooth,
modem et USB de données indisponibles. Leur intégration ne coupe donc pas
physiquement une radio et n'invente aucune inscription opérateur.

Le verrouillage efface les projections privées et les brouillons. Un lien
système déjà admis peut survivre au verrouillage selon sa politique, mais les
flux applicatifs et les commandes interactives gardent leurs époques séparées.
Une révocation du propriétaire système ferme ses canaux. Chaque attachement USB
commence en charge seule ; un mode de données exige l'autorité courante, les
capacités effectives et l'identité exacte de cet attachement. Le mode développeur
requiert en plus une authentification de l'hôte qui reste à raccorder au pilote.
Les données déjà remises au matériel ne peuvent pas être rappelées.

Les notifications privées sont filtrées par ressource lors de leur projection
et de leur activation : `MessagesRead` pour une conversation et `CallHistory`
pour l'historique d'appel. Charger un centre déjà rempli, le rafraîchir ou
publier un nouvel événement ne doit pas réintroduire les entrées d'une ressource
coupée. Le jeton de navigation n'accorde aucun droit ; son époque et l'autorité
courante sont revérifiées. La présentation publique minimale d'un appel entrant
après premier déverrouillage ne donne pas accès aux numéros ni au journal privé.

Le [journal des communications](communication-journal.md) authentifie ses objets
avec les primitives du coffre et lie les envois à leur propriétaire réel et à
leur scope. L'intention durable précède l'émission ; la conservation durable du
reçu précède son acquittement. Cache et garde de transfert bornés couvrent aussi
l'intervalle entre sortie de file et commit. `Busy` n'est pas une preuve d'absence
de doublon ; une issue inconnue ne déclenche pas un nouvel envoi. Le journal
ne prouve ni livraison opérateur, ni absence d'un envoi effectué hors du système.
Sa restauration reste soumise aux limites anti-retour arrière du coffre actuel.
Il refuse l'écriture en session temporaire. Après le premier déverrouillage,
la réception peut conserver huit capsules scellées pendant un verrouillage
normal : clé publique ML-KEM et capacité MAC d'écriture dédiée uniquement.
La clé de déchiffrement ne reste pas en mémoire. Le MAC empêche qu'un tiers
connaissant la clé publique injecte une fausse réception sur disque ; il lie
l'enveloppe, le scope et l'objet avant toute décapsulation. Cela n'authentifie
pas l'expéditeur d'un SMS. Changement de compte, révocation, arrêt ou faute
retirent aussi cette capacité d'écriture. Une capsule n'est acquittée au modem
qu'après commit et nouvelle vérification de l'autorité ; sa saturation laisse
le reçu au modem. L'import dédupliqué après déverrouillage précède son retrait.

L'ABI 21–24 sépare la réservation d'une intention, sa soumission, son état et
l'abandon d'une réservation vierge. Les identités aléatoires sont préparées hors
SVC et liées au véritable propriétaire. Deux envois volontaires de même contenu
ont des identités distinctes. Une même identité en file exige un contenu exact ;
après commit, la consultation d'état remplace toute resoumission. Une réservation
perdue après verrouillage est explicitement périmée, sans nouvel envoi automatique.
Une faute de stockage efface les caches privés, les actions, les clés et la
capacité de réception ; les contrôles de rendu du superviseur restent nécessaires.

La notification conserve sa source durable jusqu'au commit du centre puis à
l'acquittement du journal. Une coupure entre les deux est idempotente. Les
tentatives sont bornées à six par réveil ; après échec persistant, la donnée
reste sur disque et attend une mutation, un déverrouillage ou une actualisation
explicite. Une file temporaire vide ne signifie pas que la donnée a été traitée.

Les collections OGST v2, quotas persistants partagés et collecte coopérative
sont des mécanismes de stockage implémentés ; ils ne changent pas les droits
d'accès aux communications. Les valeurs privées restent chiffrées par le Runtime,
avec portée, identité et révision liées à leur authentification. Une réservation
protège une capacité contre les autres écrivains, mais peut encore nécessiter
une collecte pour disposer d'espace physique d'écriture. Une erreur ne vaut
ni commit ni autorisation d'acquitter le réseau. Le format physique v1 reste
par défaut ; la conversion vers v2 copie et vérifie une destination vierge,
conserve la source et ne convertit pas implicitement un coffre utilisateur.
Les archives et checkpoints paginés v2 restent soumis aux quotas. Ils ne
suppriment ni les bornes de travail et de mémoire, ni les limites anti-retour
arrière du coffre. Une purge ne peut pas être déduite d'un manque de place :
les faits d'idempotence et les opérations ambiguës exigent leur propre politique.
La purge explicite d'un contenu terminal exige une notification acquittée et
l'absence de suivi de livraison actif ; elle conserve les faits d'intention et
de redélivrance. Les états inconnus, MMS et SMS multipart restent protégés du
retrait. La migration logique vérifie le journal source avant publication
atomique et refuse une source modifiée pendant la copie. Elle n'ajoute aucune
protection matérielle contre le rejeu d'un ancien disque complet.

Le backend [IMS](../crates/ims/README.md) compose désormais UICC/PDP injectés,
inscription, associations [ESP](../crates/ipsec/README.md), dialogues et
renouvellement. Sa présence n'admet aucun opérateur ou matériel. Digest AKA
reçoit le résultat de l'UICC sans clé Ki, lie sa réponse
au challenge et au ticket courant, et vérifie l'authentification mutuelle ;
AUTS n'est pas un succès. Digest et ESP utilisent les primitives RustCrypto
retenues par leurs crates. L'association ESP avec des clés AKA v2 masquées reste
refusée faute de contrat d'interopérabilité établi ; aucun repli implicite ne
réemploie des clés v1. Les secrets possédés sont effacés à leur destruction,
sans promesse d'effacer toutes les copies de pile ou de registres.

Le transport SMS sur IMS lie le RP-ACK attendu à la référence RP, aux identités
SIP de l'échange et à l'IP-SM-GW configuré. SIP 202 ne prouve pas l'acceptation
du SMS. Un SMS, rapport ou WAP Push entrant ne reçoit son RP-ACK qu'après
confirmation de persistance par le propriétaire du reçu. Le verrouillage
efface et refuse les réceptions qui n'ont pas été commitées ; il ne fabrique
aucun accusé positif pour libérer un buffer. Ce profil exige SMSC, PSI et
IP-SM-GW explicites et ne fournit ni découverte automatique de ces paramètres
sur l'UICC, ni RP-SMMA, ni prise en charge du profil sans MSISDN.

Le raccord [média](../crates/media/README.md) exige séparément l'autorité courante,
le pair/port/payload attendus, le worker de codec admis et les événements du
pilote audio. PCMU/PCMA sont les seuls codecs négociables dans ce sous-profil ;
aucun codec natif n'est intégré. Le profil RTP/AVP sur PDP explicitement choisi
n'apporte pas de chiffrement ou d'authentification SRTP. Les associations ESP
de signalisation ne constituent donc pas une preuve de protection du média.
Mise en attente et révocation effacent les buffers et ferment la publication ;
seul l'acquittement du pilote constate l'arrêt effectif du matériel.

Une notification MMS WAP Push ne prouve ni l'identité de son expéditeur ni
l'autorisation de télécharger. SIM, origine, ports, concaténation et fenêtre
temporelle lient les fragments ; un conflit ne produit pas d'assemblage réussi.
Le journal conserve la notification et le blob scellé sous un `JournalId`.
La récupération requiert consentement, profil et route admis ; l'origine MMSC,
le type, les tailles et le PDU sont contrôlés avant conservation puis ACK.
Les pièces sont des plages privées bornées, pas des fichiers ou décodeurs
implicitement autorisés. Une erreur ou un résultat réseau perdu ne déclenche
aucun renvoi automatique.

L'eSIM exige le premier déverrouillage OS, une session actuellement ouverte,
la politique et les identités/générations de carte et de route. Le bootstrap
Wi-Fi d'une eUICC vide exige une véritable observation EID/port/canal et une
liste de profils vide ; il ne transforme pas « SIM absente » en preuve et ne
contourne pas une demande PIN/PUK. L'offre, le consentement et la confirmation
sont liés à l'opération et sa révision. Certificats et signatures RSP restent
vérifiés par l'eUICC et le SM-DP+ ; HTTPS exige sa propre confiance CA/nom/date.
La suppression d'une notification carte suit le succès serveur journalisé.
La reprise explicite relit les preuves et notifications restantes sans rejouer
une installation ou une gestion de profil ambiguë. La révocation locale ne
dépend pas du succès d'une écriture Unknown et n'effectue aucune I/O dans l'UI.

WPA, pile Bluetooth hôte, IKEv2/ePDG/EAP-AKA et codecs natifs restent à intégrer
et à qualifier. Les sous-profils et refus sont décrits dans les README de
téléphonie, IMS et média. Un profil opérateur ou un pilote BSP ne les apporte
pas à lui seul. Les vecteurs et transports injectés ne prouvent ni
interopérabilité radio ni certification opérateur. Les sondes QEMU GICv2 sur
disque jetable vérifient les vrais SVC 21–24, leur absence d'I/O, la séparation
des propriétaires, le rejeu et les retraits d'autorité. Le scénario de faute
s'exécute sur la vraie pile Background ; l'UI retire l'accès avant le nettoyage
et n'accepte à nouveau une projection privée qu'après authentification. Cette
preuve porte sur les états CPU et l'ordre des effets, pas sur les pixels déjà
soumis à un afficheur physique.

### Identité et portefeuille Cloud

Les sessions OGEN sont distinctes des sessions Admin et des identités de
transport gen-node. Une clé ML-DSA de profil ne quitte le coffre qu'en enveloppe
scellée ; les challenges lient origine HTTPS, alias, appareil, nonce, opération,
contexte et expiration. Une identité logicielle prouve la possession d'une clé,
pas l'identité physique d'un PC, une attestation TPM ou la maîtrise d'une boîte
mail. Le mode matériel préprovisionné exige un registre administré séparément.

Les clés du portefeuille lient leur AAD au profil local, compte, identifiant,
version et algorithme. Elles sont générées et conservées localement avant
l'émission. Le serveur vérifie format, taille, autorité et politique de l'enveloppe
opaque ; il ne prétend pas vérifier le matériau privé qu'il ne peut déchiffrer.
Un résultat de mutation perdu exige une relecture du journal, pas une nouvelle
rotation automatique. Les anciens exports revalident les restrictions actuelles
et celles de la version. Une révocation ne rappelle pas des octets déjà reçus.

Le client vérifie le chaînage d'audit et conserve un point chiffré par compte.
Ce point limite les retours arrière du serveur relatifs à une histoire déjà vue ;
un administrateur de base et un rejeu d'un ancien disque restent dans les limites
explicites du système. Les enveloppes initiales sont liées au profil local :
le partage cryptographique et la récupération sur un nouveau profil exigent un
protocole de réenveloppement admis. Les métadonnées seules ne récupèrent pas une clé.

Les intentions de l'assistant futur traversent le broker d'actions existant.
Le fournisseur n'obtient aucun accès global en activant le microphone, aucune
autorisation Admin de publication et aucune clé de coffre. Consentement de
microphone, partage de contexte, permission de l'action et confirmation sont des
contrats distincts. Les réponses tardives, verrouillage et changement d'époque
retirent l'accès ; l'UI n'exécute ni réseau ni cryptographie.

### Composants natifs sous contrôle Rust

L'autorisation de composants natifs ne vaut pas admission de n'importe quelle
version. Aucun codec C/C++ ou moteur IKE natif n'est lié par cette modification.
Une intégration devra fixer sa provenance, sa version corrigée, ses options et
son empreinte, limiter ses entrées/sorties et l'isoler de l'UI, du coffre et des
clés SIM. Les décisions d'autorisation et les échéances restent dans les
propriétaires Rust. Un wrapper FFI ne rend pas un parseur natif sûr à lui seul.

La vérification des sources amont du 15 novembre 2026 s'appuie sur les
[avis strongSwan](https://www.strongswan.org/security/), les
[avis hostap/wpa_supplicant](https://w1.fi/security/) et le
[contrat d'isolation des décodeurs Android](https://developer.android.com/media/platform/in-process-codecs).
Ces projets constituent des références à évaluer, pas des dépendances déjà
admises ni une garantie d'absence de vulnérabilité. L'absence actuelle de
portage isolé reste visible comme capacité indisponible.

## Terminal et administration locale

La [console locale](terminal.md) ouvre des onglets utilisateur après déverrouillage.
L'édition du texte ne détient aucun accès au coffre. Le superviseur résout la
commande `sudo` en une opération typée avant d'afficher la demande. L'écran
système reçoit le secret local à part. La vérification réutilise la méthode et
le compteur d'échecs du coffre. Un permis consommable une fois couvre la demande,
son onglet, la session d'exécution, le profil, la portée, la révision du registre
et l'époque de révocation, avec une échéance monotone de 60 secondes. Un retour
en arrière de l’horloge invalide la consommation du permis. Un changement de
session invalide la demande et le permis, même si le même profil est rouvert.

Un accusé de réception des paramètres laisse la confirmation ouverte. Un
changement de méthode de déverrouillage ou de disposition du clavier annule la
demande. Dans ce cas, comme à l’expiration, la surface système efface le champ
et intercepte les touches jusqu’au retour explicite. Les essais de maintenance
sont réservés aux machines virtuelles avec volume jetable.

Le dossier personnel est dans une portée réservée du profil local. L'appel 28
`SHARED_READ` retire au plus 4 Kio, une fois, pour l'instance destinataire au
premier plan après vérification de `FilesRead`. Le destinataire ne choisit aucun
chemin. Les actions déléguées ne disposent pas de cet appel. La fermeture du
coffre, la révocation de confidentialité et l'expiration rendent la copie
inaccessible. Le service retient la première échéance entre celle de la
permission et les 60 secondes du partage. Il refuse un droit à usage unique
déjà consommé. La commande de partage s'utilise directement, hors script et
hors pipeline. Les onglets, l'historique et le presse-papiers ne sont jamais
persistés comme préférences. Ne mettez aucun secret dans les arguments.
