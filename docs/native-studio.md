# Studio natif : propriété, persistance et déploiement

Studio édite un document typé ; ni Rust, JavaScript, shader ni commande système
ne sont exécutés depuis son contenu. `gen-studio` valide le document, ses
expressions et son graphe, puis produit un programme portable. Le moteur
`gen-project-runtime` l’interprète sous l’identité de l’application installée.
Le [paquet signé](../crates/package/README.md) conserve un runner ELF propre à
l’ISA et le programme vérifié ; une signature ne remplace jamais l’admission du
périphérique, la confiance envers l’éditeur ou les permissions de l’utilisateur.

## Propriétaires et travail hors rendu

`gen-studio-app` possède l’éditeur, le navigateur, les états d’interaction et les
projections segmentées. Il émet des effets typés, sans accès au coffre ou au
réseau. `kernel::projects::studio` les exécute sur Background ; le Runtime possède
les transactions de source, la clé d’auteur locale scellée et l’installation.
Cette clé reste distincte des clés d’identité et du portefeuille Cloud.
Les connecteurs passent par l’unique propriétaire réseau et sa file bornée.

Le navigateur conserve au plus32 projets et affiche une page bornée de huit.
Créer, ouvrir et supprimer utilisent les opérations du Runtime, avec révision
exacte et confirmation native de suppression. Une erreur de sauvegarde ne fait
pas abandonner silencieusement un document encore ouvert. Quitter le navigateur
retire ses libellés privés. Fermer Studio ou verrouiller le profil retire les
projections, constructions, revues et aperçus possédés.

Un changement de source programme une sauvegarde750ms après la dernière édition,
hors du dessin. Elle compare la dernière révision réellement persistée et la
révision courante ; aucun rappel périodique n’est ajouté au repos. Sauvegarder
ou construire explicitement vide cette échéance. Une erreur de stockage ne
déclenche aucune répétition automatique. Le Runtime chiffre les morceaux de
source et remplace leur index dans la même transaction ; les tests Runtime
distincts couvrent remontage et sauvegarde interrompue.

Le propriétaire capture le `DataScope` exact du profil/compte à son ouverture.
Les actions et la sauvegarde de fermeture refusent une portée différente ; une
source de l’ancien compte ne peut donc pas être écrite sous le compte suivant.
Le dernier flush conserve les contrôles d’opération du Runtime et doit précéder
leur retrait ; une faute ou un verrouillage déjà effectif n’est pas contourné.

Une scène n’est recomposée qu’après une mise à jour, dans les capacités
segmentées existantes de128 nœuds. `ScenePool` prépare trois ensembles de quatre
chunks à l’admission ; Studio conserve aussi un scratch d’un chunk pour préparer
la première scène sans double composition. La publication partage une `Arc` et
ne réécrit un ensemble que lorsqu’aucun lecteur ne le détient. Aucun chunk,
vecteur de scènes ou `Arc` n’est alloué pendant cette publication. Quand les
trois sont occupés, la dernière pose reste en attente jusqu’à leur restitution,
sans boucle d’échéance zéro au repos. Le scratch est effacé après chaque essai,
les ensembles privés à leur retrait selon les barrières du compositeur.
Le service ne conserve pas de nouveau tampon de pixels.
Un paquet construit reste limité à2Mio, dont1Mio de programme ; il
est détenu par un buffer effaçable jusqu’à remplacement, modification ou retrait.
Les limites du modèle, de l’historique et des connecteurs appartiennent à leurs
contrats communs, sans augmentation dans ce raccord.

## Construction et installation locales

Construire sauvegarde d’abord la source courante, compile réellement le
programme puis signe les octets du paquet avec la clé locale du profil. Le
résultat possède son digest et la révision exacte de source. Un changement,
une annulation, un verrouillage ou une nouvelle construction retire la revue
précédente. Le numéro de version applicative ne change pas implicitement :
l’action « Nouvelle version » applique une commande versionnée avec annulation
et rétablissement, puis il faut construire à nouveau.

La revue relit et vérifie le paquet, puis affiche nom, identifiant, version,
empreintes complètes de l’éditeur et du paquet et permissions. Son jeton opaque
expire après120s et reste lié à l’artefact, au projet et à sa révision. Le geste
final n’est disponible qu’à la dernière page de faits. Pour un éditeur encore
inconnu, il porte explicitement « Autoriser cet éditeur et installer ».
La préparation de la revue n’approuve aucun éditeur et n’installe rien.

Au geste final, le propriétaire vérifie à nouveau session, instance, époque,
digest, révision de registre et revue. Il peut alors approuver cet éditeur local,
puis demande la transaction normale d’installation. Seul son véritable reçu
permet d’afficher « installé ». Une faute de stockage pendant cette mutation
est présentée comme résultat à vérifier ; elle ne provoque pas un second essai
silencieux. Le retrait du reçu UI ne rappelle pas une transaction déjà commise.

Publier sur le Store est une autorité séparée : compte Cloud authentifié,
clé éditeur et délégation bornée, puis validation humaine du Store.
Le [compagnon](ecosystem-publishing.md) valide, dépose, soumet et réconcilie les
paquets existants. Il n’hérite pas de la confiance locale envers la clé d’auteur.

## Aperçu et entrées/sorties

L’aperçu démarre hors ligne et indique qu’il utilise les valeurs initiales.
Son hôte refuse les entrées/sorties plutôt que retourner un succès fictif.
Une demande distincte de lecture/test nécessite la véritable permission Internet
de Studio. Elle crée un périmètre exact : application Studio, génération de
l’instance, époque, session de moteur, identifiant et révision du projet.
Les droits d’une application installée ne sont pas prêtés à cet aperçu.

Le service mémorise la révision de politique à l’admission. Un changement de
droits, de source ou d’époque, la sortie de l’aperçu et la suspension annulent
uniquement les opérations de ce périmètre et effacent les valeurs retenues.
Les réponses tardives d’un périmètre retiré sont refusées. La file retient au
plus quatre effets ; les mutations exigent leur revue native supplémentaire,
et l’aperçu lui-même ne les autorise pas.

Le premier chemin réseau disponible peut utiliser une IPv4 unicast littérale
et un transport explicitement déclaré sans TLS avec `allow_cleartext=true`.
Les noms HTTPS exigent une autorité de confiance et une liaison administrées,
distinctes de celles du Cloud. Un emplacement d’authentification privée non
configuré demeure indisponible. L’éditeur n’invente ni certificat ni secret.

## Applications installées : connexions et retrait

Paramètres → Applications → Accès de l’application présente « Connexions
déclarées » pour un programme ABI6 installé. La liste provient du programme
chargé depuis son paquet signé, avec l’artefact et la cible validés ; aucun
document d’éditeur non installé ne peut lui être substitué. Elle conserve au
plus huit métadonnées par page, sur quatre pages, dans une projection de moins
de4Kio. La vue conserve une seule page et ne recharge rien pendant le dessin,
le défilement ou au repos. Une actualisation garde les lignes présentes.
La colonne canonique est centrée sur PC, et ses cibles utilisent la même
géométrie que le dessin.

Seules les connexions TLS Basic/Bearer prises en charge proposent la
configuration ; les autres restent visibles avec leur limitation. L’absence
d’identifiant et un protocole non pris en charge sont distingués. Cette liste
n’annonce ni connexion réussie ni secret applicable à partir d’un simple
enregistrement local. Le dialogue protégé montre ensuite la destination
exacte et traite saisie, remplacement et suppression sans révéler le secret
dans les projections, effets ou documents.

Configurer une application fermée prépare une instance Background bornée,
sans fenêtre ni changement de premier plan. Le propriétaire retient un seul
programme vérifié pour la durée du dialogue et lie son autorisation à
l’artefact, l’instance, l’époque, la révision de politique et au `DataScope`.
Les demandes de sélection possèdent un compteur monotone distinct de l’époque
native, et les réponses périmées sont rejetées. Annulation, fin ou révocation
retirent le contexte et terminent seulement l’instance Background créée pour
cette opération. Une instance déjà en cours n’est pas arrêtée arbitrairement.
Les flux utilisant l’ancien secret sont annulés avec leur portée exacte ;
l’incertitude d’une mutation reste conservée. La prochaine interaction rebinde
une nouvelle session, sans soumission automatique de l’ancien travail.

Les accès de Studio et ceux de chaque application installée appartiennent à
leurs espaces chiffrés distincts : installer ne copie aucun secret de l’éditeur.
Le dialogue de retrait d’une application ABI6 impose deux choix explicites,
« Conserver les données » ou « Tout effacer », liés à son artefact et à la
révision exacte du registre. Conserver termine la sauvegarde des valeurs
acceptées avant le retrait ; effacer retire données et accès locaux dans la
transaction du Runtime. L’interface n’annonce le résultat qu’après le reçu
réel et décrit une écriture incertaine comme résultat à vérifier.

## Assistant et validation

Un assistant approuvé emprunte le projet ouvert et applique les mêmes commandes
atomiques à la révision exacte. Le reçu de cette opération n’est émis qu’après
la sauvegarde réelle et contient sa nouvelle révision persistée. Un manque de
slot de projection diffère seulement la vue ; il n’efface pas ce reçu durable.
Une source
obsolète est refusée ; une écriture incertaine ne doit pas être rejouée sans
réconciliation. L’assistant ne dispose pas d’un second Workspace ou d’un
privilège implicite de signature, d’installation ou de publication.

Les outils d’auteur vérifient identifiant, révision et digest de source
canonique. Valider compile réellement le modèle ; construire réutilise le
ticket de construction de l’éditeur et ne fournit que l’ISA du runner embarqué.
Une autre ISA est explicitement indisponible sur ce propriétaire. Le résultat
de construction porte les véritables digests du manifeste et du paquet.
`Reviewed` signifie uniquement que la fiche locale d’installation est prête ;
son jeton reste opaque au modèle, et l’utilisateur conserve le geste final.
Naviguer vers une page existante change la projection, sans modifier la source.
Les opérations Store soumettre/réconcilier restent indisponibles depuis cet
outil natif ; leur chemin authentifié existe dans le compagnon séparé.

La configuration d’un emplacement Basic/Bearer émet seulement les métadonnées
de la connexion et de sa portée. Le propriétaire sauvegarde sa source exacte,
exige TLS sans repli en clair et confie l’autorisation au dialogue protégé de
l’OS. Le secret ne traverse ni document, ni programme, ni scène applicative.
Un emplacement partagé par plusieurs connexions ne choisit pas arbitrairement
une origine : la connexion sélectionnée fait partie de la demande.

Les preuves de format/Store et des runners ARM/x86 sont conservées dans
`artifacts/ecosystem-next/studio-package-validation.json`. Elles couvrent la
signature réelle et la compatibilité, pas une exécution de l’interface native.
Le helper `kernel/src/projects/studio_tests.rs`, seulement compilé dans
`el0-selftest`, s’insère dans la fixture QEMU à disque jetable marqué : navigateur,
sauvegarde différée, réouverture, vrai paquet, revue/installation, mise à jour,
reçu après sauvegarde, portée d’aperçu et suppression confirmée. Son résultat
d’exécution doit être rapporté séparément des tests hôte et de la compilation.

Le parcours interactif `scripts/smoke_studio.py` utilise les véritables entrées
QMP et un coffre chiffré jetable, sur une image déjà compilée et vérifiée. Il
ne compile, ne signe et ne flashe rien. Sur PC, le producteur doit préparer
auparavant la fixture EFI correspondant exactement à l’image et au BSP ;
`pc.existing_prepared` n’effectue ensuite qu’une recherche et une vérification.
Une ancienne image ou fixture ne reçoit pas l’identité des sources courantes.

Le parcours couvre création, trois poses de déplacement pendant les publications,
saisie native, fermeture réelle de la tâche et rechargement de la source. Il
compare les pixels du texte et sa position après réouverture. Pour le verrouillage,
il attend l’accusé de modification du propriétaire Background, envoie F12 avant
les 750 ms de sauvegarde différée et vérifie le drain, le retrait des projections
privées, le véritable déverrouillage puis les pixels rechargés. La fin de
l’authentification et celle du relais animé des entrées sont observées
séparément ; aucun délai fixe ne remplace leur état effectif.

Les rapports `artifacts/ecosystem-next/studio-{arm,pc}/studio.json` portent
l’empreinte exacte du noyau, les résolutions et le délai invité du drain. Ils
ne mesurent ni FPS matériels ni temps CPU hôte. L’observation facultative d’une
capture sur la VM possédée précède l’intervalle critique de verrouillage et
n’ajoute aucune commande privilégiée à l’éditeur de production.
