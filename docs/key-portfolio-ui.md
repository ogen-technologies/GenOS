# Présentation native du portefeuille de clés

**Paramètres → Portefeuille de clés** conserve une seule fenêtre système. Les
services possèdent cryptographie, journal, stockage, HTTPS et preuves d’appareil ;
l’UI reçoit des métadonnées autorisées et émet des commandes typées. Aucune clé
privée, enveloppe scellée, phrase de coffre ou session Cloud ne traverse Canvas.

## Parcours livrés

La liste présente huit clés au maximum avec pagination explicite. La fiche
sépare version historique, matériau et enveloppe ; elle présente l’empreinte
entière en deux lignes numérotées, les états, destinataires, validité UTC et
politique d’export privé. L’historique paginé conserve événement, acteur, clé,
séquence, révision et empreinte. Son témoin est vérifié par le service contre
l’ancre locale : il ne constitue pas une transparence externe inviolable.
Une version historique reste en lecture seule, même si son état affiché est actif.

Créer une clé ML-KEM-768, ML-DSA-65 ou XGEN-K512, renouveler et révoquer demandent
confirmation. Le service reçoit la révision et la version effectivement
examinées. Une soumission ne modifie jamais les métadonnées affichées.

La liste d’appareils distingue appareil courant, état, époque d’autorisation et
preuve d’identité. La fiche montre l’identité complète. La révocation d’un autre
appareil est confirmée sur son époque ; ce parcours ne révoque pas l’appareil courant.
Configurer un nouveau profil demande son nom et l’alias du compte destinataire,
avec le clavier natif borné. Le nom contient au plus 64 octets UTF-8, l’alias 86 ;
la validation d’adresse est partagée avec le système. L’alias est normalisé en
ASCII minuscule à la soumission. Depuis un appareil de confiance, un code de 32
caractères hexadécimaux minuscules ouvre la proposition : compte, identité,
empreinte de réception et expiration sont visibles avant l’approbation. Le code
seul ne donne aucun accès. La vérification de l’approbation est une action
manuelle ; l’UI ne poll pas le service et ne fabrique aucune étape réussie.

Un coffre local persistant ouvert sans session Cloud propose aussi **Configurer
cet appareil**. Cette exception admet uniquement le formulaire d’enrôlement et sa
vérification manuelle. La page conserve `available=false` ; elle n’autorise ni
lecture de clés ni autres opérations du portefeuille. Le verrouillage la retire.

L’enrôlement n’autorise pas automatiquement toutes les clés. Depuis une fiche
active, **Autoriser sur un appareil** présente les destinataires paginés ; une
sélection ouvre leur identité, empreinte de réception et époque. La confirmation
lie une seule clé/version à cet appareil, cette époque et cette empreinte. Le
partage conserve le matériau et son empreinte ; il ne constitue pas un export
privé brut. La politique `exportable` reste distincte des droits sur les enveloppes.
Un refus de capacité certain affiche qu’aucune autorisation n’a été ajoutée.
Si le journal indique une issue incertaine, l’UI demande la réconciliation sans
prétendre que l’autorisation a échoué. Le parcours ne relève ni le journal local
de 14 336 octets ni le record chiffré de 16 Kio.

**Importer dans ce profil** n’est proposé que pour une clé active dont l’absence
locale a été constatée et dont les métadonnées authentifiées portent `importable`.
La commande importe uniquement une enveloppe déjà
autorisée. L’état `Available` vient de la vérification du matériau par le service,
jamais de la seule présence de métadonnées ou du clic. Un état `Unknown` est
affiché comme non vérifié. Après acquittement de partage/import, la fiche de la
clé reste ouverte si la page renvoyée contient son identité.

## Secours et limites du périphérique

Le secours distingue kit local préparé, vérification locale, ancre Cloud active,
époque, couverture actuelle et prochain kit. Les clés actives sans secours
restent comptées explicitement ; couvrir les clés dont la politique exige le
secours ne transforme pas les autres en clés protégées. L’activation du prochain
kit exige l’époque attendue et toute la couverture requise, puis une confirmation
liée à son empreinte. Le service refait ces contrôles. La révocation cible
l’époque et l’empreinte actives. L’abandon n’est proposé que pour le kit local
non vérifié qui n’est pas le kit Cloud actif ; le service vérifie aussi qu’il
n’a jamais été publié ni utilisable comme destinataire.

Les BSP actuels ne composent aucun support d’échange utilisateur pour cette
cérémonie. La vue l’indique et donne les étapes du
[compagnon Rust pour PC](cloud-recovery-companion.md) : préparer, exporter,
relire et importer indépendamment. Elle ne crée pas de fichier fictif, ne
présente pas d’export réussi et ne demande aucun secret personnel dans une ligne
de métadonnées. La création/exportation/rotation complète d’un kit depuis une
interface native de fichiers reste à composer avec un vrai média admis.

## Durée de vie, rendu et budget

`Projection.page` est exclusive : clés, appareils, destinataires, événements,
versions, secours ou enrôlement ne s’empilent pas dans le propriétaire UI.
Chaque collection conserve huit éléments au plus avec son curseur exact. Les
deux champs utilisent `gen_desktop::text::TextBuffer`, sans allocation ni moteur
de saisie supplémentaire. Les projections de lignes, la validation des champs
et le rendu ne font ni I/O ni crypto. Les commandes contenant le formulaire ne
sont construites qu’à la soumission, hors dessin.

Les routes partagent les transitions natives bornées à 220 ms et quatre poses
d’identité, sans conserver un second payload de page. L’entrée asynchrone utilise
une pose d’attente sans secret ; la page autorisée reste lisible jusqu’à la
réponse. Un échec de retour conserve une page avec actualisation possible. Une
seconde commande Retour peut quitter une navigation encore en file. Les modes
de mouvement réduit et sans animation ne gardent aucun chronomètre de transition.
La flèche Retour unique utilise la navigation commune : en haut à droite pour
un droitier, en haut à gauche pour un gaucher. Seule l’action **Annuler** reste
dans les confirmations, sans seconde flèche fixe.

Requête exacte, génération, époque de confidentialité et révision sont contrôlées
avant application. Une réponse tardive ne peut rouvrir une page ni changer de
compte. Un refus d’authentification retire aussi la page sans exiger une nouvelle
révision de contenu. Les métadonnées précédentes restent consultables après une
erreur de lecture, avec les mutations désactivées. Une écriture incertaine exige
la confirmation du renvoi exact conservé par le service. Le verrouillage, la
révocation et la sortie effacent page, brouillons et confirmation, et annulent
la requête courante. Une seule annulation exacte reste réémissible si la file
est pleine ; aucune mutation n’est recréée pour la contourner.

Sur l’ABI hôte 64 bits testée, le propriétaire mesure **2 808 octets**, contre
3 008 avant cette restructuration ; le plafond testé reste **4 Kio**. Cette
mesure inclut la page exclusive, les deux brouillons, requête/annulation en
attente, confirmation et quatre poses. Elle ne compte aucun bitmap et ne cache
pas de tableau sur un tas supplémentaire. La géométrie isolée est partagée par
le dessin et les cibles tactiles ; seules les lignes visibles sont formatées.
Canvas, matériaux, caches privés et régions de dommages restent ceux du système.

Les tests ciblés vérifient confirmations, pagination, versions en lecture seule,
enrôlement, destinataires exacts, présence locale non optimiste, erreurs de capacité,
secours, annulation, réponses obsolètes et effacement des brouillons. Les rendus
CPU et les scènes GPU restent sans allocation pendant caches froids/chauds et
transitions interrompues ; les pixels CPU verrouillés sont indépendants des
codes/identités précédemment consultés. Ces preuves hôte ne mesurent ni FPS GPU
physiques ni latence d’un opérateur Cloud déployé. Les campagnes réseau, QEMU et
périphérique ont leur qualification séparée.
