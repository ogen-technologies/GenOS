# Parcours et clôture de l’écosystème

La clôture suit chaque parcours demandé, son propriétaire et sa preuve. Une
préférence mémorisée, un composant graphique et un moteur effectivement admis
ont chacun un état explicite. Les rapports de la livraison précédente restent
attachés aux binaires qui les ont produits ; les compléments ont leurs preuves
dans `artifacts/ecosystem-completion/` et les rapports spécialisés liés ci-dessous.

| Demande | Parcours et propriétaire | État fonctionnel et dépendances |
| --- | --- | --- |
| Notifications système et applications | SDK → admission noyau → Runtime → centre global | Origines distinctes, canaux, reçus durables, préférences et Push scellé ; [contrat](global-notifications.md) |
| Notifications sur Accueil et verrouillage | Projections privées/expurgées → Canvas commun | Cartes entre heure et recherche, contenu masqué au verrouillage, retrait des routes et des pixels privés |
| Inscription OGEN Cloud | Formulaire natif → propriétaire TLS → preuve ML-DSA → session de compte | Inscription, connexion, enrôlement de deux appareils et réception authentifiée ; origine et CA explicitement configurées |
| Économie d’énergie | Préférence chiffrée → Dispatcher/Pacer | Quota ordinaire CPU0 de 30 ms/100 ms, dette reportée et plafond ordinaire de 30 Hz ; [limites et priorités](energy-saver.md) |
| Portefeuille de clés Cloud | Runtime/Gen-Cypher, service réseau, pages exclusives | Clés, historique vérifié et versions, appareils, partage individuel confirmé, import, secours et reçus ; [UI](key-portfolio-ui.md), [client](cloud-client.md) |
| Fenêtres et déploiement PC | UI desktop, BSP x86-64, bundle/version/autorités | Fenêtres natives et bundle EFI autonome ; [référence et commandes](pc-bringup.md). Le modèle physique conserve ses admissions propres |
| Store mobile et PC | Catalogue → fiche → paquet vérifié → consentement → Runtime | État local installé/actualisable, ouverture et suppression ; publication du compte éditeur distincte de la revue Admin ; [contrat](ecosystem-store.md) |
| Préparation des prochains PC | Device Lab capture/relecture → plan de port → recette → paquet | Inventaire borné, dépendances matérielles et versions traçables ; [pipeline de construction/publication](device-lab-build-release.md) |
| Futur créateur d’applications | Contrats de projet/révision, validation de GAPP, délégation et reçus | Validation/soumission/réconciliation de paquets existants. Le compilateur et l’interface du créateur attendent le code annoncé |
| Futur assistant | Paramètres → service Background → registre/Runner → broker → projection | Consentements persistants, admission, annulation, génération/époque et confirmation d’action. Recherche reste active en l’absence d’un moteur admis |

## Frontières de raccordement

Le service traite les `Effect` de façon exhaustive : ajouter un effet impose
une décision dans le superviseur à la compilation. Les refus connus ont leur
branche explicite. Les messages de retour conservent leur requête et leur
époque ; verrouillage, changement de compte et fermeture de la vue retirent
les données et les travaux correspondants.

Le portefeuille retient une seule page de données à la fois. Les poses de
transition contiennent les routes et les coordonnées, sans dupliquer listes,
clés, commandes de confirmation ou pixels. Son propriétaire UI conserve la
borne de 4 Kio. Les entrées clavier et le Retour sont ceux du système.

Le Store consulte la version et l’empreinte du registre local. La sélection
d’une fiche ne télécharge pas son paquet ; l’utilisateur choisit ensuite
l’installation ou la mise à jour. La signature, l’identité, la version et
l’autorisation d’éditeur sont encore vérifiées par le Runtime avant commit.
Une fiche déjà installée propose Ouvrir et Désinstaller. La confirmation de
suppression partage la géométrie adaptative du dessin et des appuis.

La [publication éditeur](ecosystem-publishing.md) passe par une preuve de
possession de clé, une délégation Cloud liée à l’audience Store, la validation
du paquet signé et un reçu réconciliable. La file de clés éditeur et la décision
sur la famille ARM/x86 restent des opérations du reviewer Admin/TOTP. Le compte
éditeur ne peut pas s’attribuer ces droits ni approuver sa propre publication.

## Secours sur média explicitement possédé

`gen_runtime::cloud::media` fournit un échange borné de 33 secteurs : un en-tête
et au plus 16 Kio de capsule chiffrée. Son appelant possède déjà le périphérique
et son admission. Le marqueur de format ne donne aucun droit sur un volume
physique. La préparation refuse un support non vide ou d’une autre taille.

L’export écrit les secteurs, synchronise, écrit le commit, synchronise et relit
la capsule entière. Une reprise identique ne réécrit pas la capsule et renouvelle
la barrière de durabilité. Un export partiel ne devient pas implicitement un
support neuf. Chaque I/O conserve le probe d’époque et d’échéance du superviseur.
Un retrait empêche la suite et le reçu ; les octets déjà durables restent sur
le support.

Le statut vérifié exige l’import du canary dans un second volume neuf, avec un
autre profil, puis sa fermeture et son remontage. Le mauvais code et le kit
révoqué sont refusés avant écriture de ce volume. Le code personnel reste
séparé de la capsule et n’entre ni dans la projection du portefeuille ni dans
les journaux.

Le compagnon Linux compose aujourd’hui cette voie avec de vrais `FileDisk`
exclusifs et crée les sorties en mode 0600 :

```text
recovery-media-create <nouveau-fichier-média>
recovery-media-export <profil-fermé> <média> <identité-publique-du-média>
recovery-media-verify <profil-fermé> <média> <identité> <fichier-code-séparé>
```

Le kit est préparé avec la cérémonie du [compagnon](cloud-recovery-companion.md).
Les mots de passe passent sur stdin ; le code personnel reste dans son fichier
privé. Le portage natif normal ne possède pas encore un second média USB pour
cette opération : l’UI l’indique et conserve les autres opérations de secours.

## Qualification et éléments fournis ultérieurement

Les preuves QEMU ne qualifient ni un contrôleur physique, ni une autorité EFI de
production, ni un domaine serveur public. Le déploiement matériel conserve les
contrats de puissance, DMA, récupération et propriété des volumes du Device Lab.
Le mode Économie est une politique d’admission et de présentation ; sa validation
fonctionnelle est distincte des mesures de consommation et de FPS présentés.

Les moteurs vocaux et le créateur seront raccordés lorsqu’ils seront fournis.
Leurs ports n’accordent ni autorité Admin, ni clé de coffre, ni permission de
publication à partir d’un simple nom d’application ou d’une proposition vocale.

## Validation de la clôture

Le rapport de clôture (fichier local `artifacts/ecosystem-completion/validation.json`)
référence les sources et chaque preuve par empreinte. La suite commune compte
1 698 tests Rust, 394 tests Python et 68 tests Node réussis, sans additionner
les passages ciblés qui recouvrent ces suites. `verify-core`, Clippy strict,
les compilations de contrôle ARM GIC2/GIC3, rustfmt et Prettier passent aussi.

Les parcours QEMU ont exercé la fiche Store avant téléchargement, le consentement,
l’installation et le lancement d’un GAPP ; les réglages Assistant/Économie après
redémarrage ; puis deux profils indépendants pour inscription, enrôlement,
approbation, partage choisi, import et verrouillage. Le bundle PC courant a
démarré depuis son archive sans compilation ni signature côté consommateur.
Les tests navigateur et serveur natif couvrent la délégation éditeur, la revue
Admin/TOTP et leurs révocations avec Mongo/Redis jetables. Ces services locaux
utilisent un profil d’observation ; ils ne qualifient pas l’admission de confiance
ou l’ingress public de production.

Les anciennes preuves Push et pilotes PC restent attachées à leurs images
d’origine. Elles ne sont pas réattribuées aux nouveaux exécutables. Les nouveaux
parcours conservent leurs propres configurations TLS et empreintes, et les
conteneurs, volumes et credentials jetables de cette clôture ont été retirés.
