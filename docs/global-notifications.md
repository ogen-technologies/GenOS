# Notifications globales

Le centre de notifications appartient au superviseur. Les notifications système
et applicatives ont des origines distinctes : une application ne peut pas se
faire passer pour le système, une autre application, un appel actif ou une
entrée du journal des communications. Les appels et SMS existants réutilisent
le même centre et conservent leur ordre commit du journal → commit du centre →
acquittement de la source.

## Publication native

Le manifeste signé déclare la ressource `notifications` (index 21, ajoutée à la
fin des ressources existantes). Sa déclaration ne constitue pas un accord de
l'utilisateur. Le SDK `Services::notification` conserve les commandes typées
`Subscribe { channel, enabled }` et `Publish { channel, sequence, title, body }`.
OGNP/2 ajoute `notification_register`, `notification_publish_registered` et
`notification_status`. Le reçu Background de l'inscription fournit la génération
durable à utiliser ; une admission seule ne la remplace pas.
Le canal est un entier non nul propre à l'application ; la séquence monotone
est conservée par l'application entre ses publications. Une ancienne séquence
ne réaffiche pas une notification déjà retirée. Réactiver un canal ne remet pas
son compteur à zéro.

L'ABI 25 copie un message OGNP/1 ou OGNP/2 strict de 250 octets maximum, sans identité de
source ni cible système dans le message. Le contexte EL0 fournit l'identité
réelle et la génération. L'admission vérifie la session, le scope, les droits,
les capacités déclarées et le quota. Elle ne fait ni allocation, ni I/O, ni
cryptographie. L'identifiant retourné est une admission locale, pas une promesse
de conservation ou de présentation. Une annulation d'abonnement peut être admise
sans réaccorder le droit de publication ; elle ne touche que les données de son
propre propriétaire.

Background traite au plus une commande par passage. Avant le commit, il vérifie
à nouveau instance, scope, époque, stamp et lease. Un échec ne déclenche aucun
rejeu automatique. Les projections ne sont publiées qu'après commit. Le format
OGNC/4 conserve les canaux, générations, incarnation d'installation et préférences ;
le lecteur accepte toujours OGNC/1 à OGNC/3. Les canaux désactivés gardent
leur séquence afin d'éviter le rejeu.

L'incarnation est la révision de l'objet contenant la clef applicative enveloppée,
lue dans le catalogue monté en mémoire : elle reste identique lors d'une mise à
jour, disparaît à la désinstallation et change à la réinstallation, même après
redémarrage. Chaque canal coûte huit octets supplémentaires, soit 128 octets
pour seize canaux, dans la limite inchangée de 12 Kio. Aucun objet, syscall ou
champ wire supplémentaire n'est créé. Chargement, publication et import
réconcilient cette incarnation hors cadence graphique ; la projection filtre
également les anciens centres encore en mémoire. La suppression d'une app
depuis le compte A ne peut donc pas réactiver un canal du compte B. OGNC/1–3
ne possède pas cette preuve : ses canaux applicatifs sont retirés, sans adopter
implicitement la clef actuelle. Une nouvelle inscription authentifiée obtient
une nouvelle génération ; les réglages de ces seuls anciens canaux sont à
choisir de nouveau. Les notifications système et les réglages du centre sont
conservés. Les mises à jour ordinaires d'une app conservent ses réglages.
Les identités intégrées exactes d'`AppId::ALL`, immuables et non
désinstallables, utilisent l'incarnation fixe 1 ; aucun autre identifiant réservé
ne reçoit cette autorité. Les applications installables exigent toujours leur
objet de clef durable, y compris après redémarrage.

Les bornes sont de 32 notifications, 16 canaux globaux et quatre canaux par app,
huit admissions par app et par minute, huit demandes en file. Le propriétaire
mémoire de file, débit et huit reçus est inférieur à 8 Kio. La commande Rust vaut
264 octets sur l'hôte 64 bits : l'ajout de la génération coûte 64 octets pour
les huit places, sans agrandir le wire. Le
document chiffré reste dans la limite existante de 12 Kio. Une app ne peut pas
retenir plus de quatre entrées, ni épingler une notification pour échapper aux
quotas. Les files et contenus privés sont effacés à la fermeture de session,
au changement de scope ou à la faute. Les signatures de paquet et le succès de
transport ne confèrent aucun droit de notification.

## Présentation et verrouillage

L'accueil affiche deux cartes compactes, Système et Applications, entre l'heure
et la recherche. Elles utilisent la géométrie commune pour les pixels et les
appuis et donnent accès au centre détaillé. Les cartes suivent l'état de la vue
et s'effacent pendant son réagencement ; elles ne créent ni timer décoratif ni
surface pleine supplémentaire. Sur PC elles restent dans l'accueil sous les
fenêtres.
Système regroupe les producteurs supervisés, dont les faits du journal de
Communication. Applications contient les publications admises par l'API des
apps. Cette origine ne dépend ni du nom de l'app affichant le contenu, ni de
la transformation nécessaire au verrouillage.

Au verrouillage ordinaire, seul un résumé public est conservé. Titres et corps
privés sont effacés, et les identifiants de journal/appel ne restent pas dans le
résumé. `Target::Summary { origin }` conserve seulement l'origine : aucune route,
identité de journal/appel ou inscription applicative. Cette variante de
projection est invalide pour l'activation et refusée par la publication et le
codec persistant ; ni OGNC ni la commande applicative OGNP ne changent de
format. L'origine et l'expurgation restent identiques après plusieurs passages.
La variante réutilise l'enveloppe mémoire déjà imposée par la cible applicative :
sur l'ABI hôte 64 bits, `Target` reste à 40 octets et `Entry` à 352 octets,
comme avant ce changement. Aucun champ, capacité, tampon ou format de
persistance supplémentaire n'est ajouté ; les 32 places restent inchangées.
Le rendu verrouillé utilise exclusivement la catégorie, le nombre et
« Contenu masqué ». Deux contenus secrets différents produisent les mêmes
pixels. Pendant le défi d'authentification, ces cartes se retirent pour garder
l'outil lisible. Aucun appui sur ce résumé n'accorde une ouverture du coffre.
Le client applique cette même fermeture lors de l'intention restrictive puis
des acquittements du service : il retire aussi les commandes et scènes de
rendu privées, sans effacer le résumé public lors d'un acquittement répété.

Une révocation générale ou un changement de compte retire même les résumés.
L'application d'une réponse revalide l'époque de vue ; une ancienne réponse ne
restaure jamais le texte après verrouillage. Après authentification, une nouvelle
projection courante recharge le centre depuis le stockage autorisé.
Le retour à une session ouverte ne suffit pas à activer un résumé conservé :
il faut cette nouvelle projection privée. Un Center expurgé ne peut ni lancer
une app, ni recréer une route à partir du résumé. Les tokens de l'ancienne
époque restent refusés ; seule l'autorité courante du service peut retrouver
la cible authentifiée dans le Center rechargé. Les coupures
de messages, d'historique et de notifications applicatives filtrent aussi les
entrées déjà chargées. L'activation vérifie le token exact et l'autorité courante
avant navigation ; elle ne transmet aucun privilège à l'application ouverte.

Le rendu CPU et GPU utilise les mêmes fonctions Canvas. Les tests vérifient les
pixels verrouillés, l'effacement des routes privées, les réponses tardives, la
reprise et zéro allocation pendant le rendu. Le système peut produire une
notification persistante, par exemple après le commit d'un changement du mode
économie d'énergie. Aucun événement de succès n'est déduit d'un clic avant cet
acquittement.

Le centre détaillé filtre Tout/Système/Apps. Les préférences Système et des
canaux applicatifs couvrent activation, bandeau, son, vibration et présence sur
le verrouillage. Réinscription et réactivation du producteur ne changent pas le
choix de l'utilisateur. Les écritures et retraits sont acquittés après commit,
avec révision/génération/époque revalidées, sans mutation optimiste de l'UI.
La désinstallation retire les canaux du compte courant dans sa transaction et
conserve le compteur de générations ; les autres comptes les retirent lors de
leur prochain chargement, avant toute projection ou import. Le mode
Concentration supprime les nouvelles sollicitations,
sans retirer l'historique. Les capacités BSP conditionnent son et vibration,
désactivés par défaut. Le consentement Cloud est distinct, désactivé par défaut.

Le bandeau emprunte l'entrée existante sans copier son contenu. Entrée 220 ms,
sortie 180 ms, durée totale quatre secondes ; Réduction des animations conserve
la durée avec présentation statique. Le délai de sortie est un réveil explicite,
sans redraw au repos. Verrouillage, révocation et disparition du token le
retirent immédiatement. Les pixels et hit-tests restent communs CPU/GPU.

Le [transport Push Cloud scellé](cloud-push.md) remet ses livraisons au même
propriétaire, y compris app fermée et coffre verrouillé. Il n'accorde pas de
droit d'exécution permanente aux applications.

Le scénario `python3 scripts/smoke_telephony_el0.py --gic 2` exerce également
trois sondes `EL0_NOTIFICATION` : bornes et encodage du message, permission
obligatoire, puis identité réelle de l'appelant et commit différé Background.
Le volume est jetable ; la sonde refusée vérifie l'absence de mutation d'un
disque non marqué. Les tests UI distincts comparent les pixels masqués et
l'effacement des routes privées. Un succès de syscall seul ne remplace pas
ces contrôles de projection et de verrouillage.
