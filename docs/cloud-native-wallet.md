# Portefeuille natif : appareils et secours

Le propriétaire Background utilise les mêmes primitives Gen-Cypher que le
compagnon Linux. Il n'exécute ni crypto ni I/O dans un rendu, un geste ou une
animation. Les actions utilisateur sont liées à une génération de vue, un
scope de données, une époque et une échéance de 30 secondes ; le propriétaire
ne se réveille pas en boucle pendant l'attente d'un consentement.

## Ajouter un profil

Sur le nouveau profil local persistant, saisir l'alias Cloud visé et le nom de
l'appareil crée une tentative chiffrée durable. Le ticket aléatoire de 32 octets
reste dans le coffre. Seul son digest SHA3-256 entre dans le challenge initial.
Le code de rapprochement de 32 chiffres hexadécimaux est public : il ne suffit
pas à autoriser l'appareil.

L'appareil déjà connecté saisit ce code, vérifie l'alias, le nom et les empreintes
de signature/réception, puis confirme. Le transcript canonique lie l'origine,
le compte, les deux appareils, les deux clés, le nonce, l'opération et la date
d'expiration. L'approbateur et le nouveau profil le signent séparément. Le
serveur revalide session, compte et appareil dans le même commit que
l'enrôlement. Un autre compte ne peut pas détourner le code vers son identité.

La preuve initiale et le challenge d'approbation expirent après 120 secondes ;
le ticket reste utilisable 600 secondes sans renouvellement implicite. Après
une réponse perdue, une reprise explicite conserve le même ticket et consulte
l'état autorisé ; une nouvelle preuve de même contenu ne prolonge pas le TTL.
Le compte attendu et l'ancre publique de l'approbateur sont sauvegardés avant
l'envoi final. Une nouvelle connexion prouve ensuite la clé du profil et
compare le compte avant toute adoption. Aucune session de l'ancien appareil
n'est transmise au nouveau.

La connexion publie une preuve de réception signée par le profil. Cette preuve
lie aussi l'époque courante de l'appareil et l'usage `portfolio.receive`.
L'identité ML-DSA doit déjà être ancrée dans le coffre destinataire : le serveur
ne peut pas inventer une nouvelle ancre en renvoyant une clé publique. Une
signature historique reste vérifiable après révocation ; elle ne réactive ni
session, ni appareil, ni destinataire.

## Autoriser puis importer une clé

L'enrôlement donne accès au compte, mais ne déchiffre pas les clés existantes.
Sur la fiche d'une clé disponible localement, choisir son destinataire puis
confirmer sa clé publique de réception et son époque autorise cette seule clé.
Les autres destinataires actifs sont conservés ; les appareils déjà révoqués
ne sont pas ajoutés de nouveau. Une clé de secours incluse doit toujours
correspondre à la politique actuelle.

Le réenveloppement part de l'enveloppe authentifiée déjà conservée localement.
Il préserve le matériau, l'empreinte, les usages, le libellé et les dates de
validité ; il incrémente la révision d'enveloppe. Les clés publiques de réception
sont comparées à leurs empreintes signées. L'autorité des destinataires est
relue et clôturée par CAS dans la transaction serveur, ce qui sérialise le
partage contre une révocation concurrente.

Le destinataire demande explicitement l'import sur la fiche de la clé. La
lecture de l'enveloppe distante est auditable et soumise aux politiques
courantes. Le client vérifie la signature à partir de ses ancres et, si
nécessaire, une chaîne d'approbations bornée à huit dépendances. Il importe
ensuite le matériau dans son coffre local et compare l'empreinte. Le statut
Disponible est publié après le stockage et le raccordement du journal d'audit.
Des métadonnées seules ne constituent pas un import.

Un résultat de POST perdu reste dans le journal exact : même opération, même
corps, même digest et même révision attendue. La reprise d'une lecture opaque
redemande cette opération, avec les restrictions courantes, plutôt que de
marquer la clé importée depuis son seul reçu. Verrouillage et annulation retirent
la requête active, sans effacer une mutation dont l'issue reste inconnue.

La capacité native actuelle reste explicite : pages de huit clés/appareils,
deux paquets publics par réponse, journal de 14 336 octets et enveloppe locale
de 16 Kio. Le format cryptographique et le serveur acceptent davantage de
destinataires que certaines combinaisons locales. Un dépassement refuse le
partage avant son POST et conserve le journal ; aucune autorisation ajoutée
n'est annoncée. Étendre cette capacité demandera des objets fragmentés
atomiquement, sans relever les limites des primitives cryptographiques.

## Secours personnel

La page Secours distingue préparation locale, vérification par import indépendant,
publication/activation serveur, retrait et nombre de clés couvertes. Les clés
créées avant le kit ne deviennent pas récupérables par l'apparition d'une
simple métadonnée. L'activation du prochain kit exige le réenveloppement des
clés dont la politique réclame un secours. La révocation utilise époque et
digest attendus ; elle n'efface pas une copie de clé déjà reçue. Un kit jamais
vérifié et jamais publié peut être abandonné explicitement, sans supprimer les
clés du portefeuille.

Aucun BSP normal ne compose aujourd'hui un second média utilisateur dédié à
ce parcours. La page native ne simule donc pas un export, une saisie secrète,
une restauration ou un état Vérifié. Elle dirige vers le
[compagnon de secours](cloud-recovery-companion.md), qui dispose d'une image
fermée verrouillée et d'un transport fichier réel. L'API générique sur
`BlockDevice` permet un média explicitement marqué, la relecture après flush et
le canary réellement importé/remonté ; cela ne qualifie pas un port USB physique
non composé par son BSP.

Le secret personnel demeure séparé du kit, et aucune clé privée brute n'entre
dans la projection ou le serveur. Les opérations du compagnon peuvent ouvrir
les données d'un profil PC contenant des paquets x86 sans exécuter ces paquets.
Le contexte ARM historique refuse leur exécution ; il ne bloque pas la
récupération du coffre et ne réécrit pas l'image lors de ce refus.

## Portée des preuves

Les tests de codecs utilisent notamment des transcripts publics produits par
le vrai serveur gen-node et son vérificateur ML-DSA. Les tests Runtime couvrent
deux profils, l'empreinte après import/remontage, les ancres isolées par compte
et le ticket conservé après verrouillage. Les tests serveur incluent les routes
natives, Mongo en replica set et Redis jetables, la révocation, les signatures
altérées et l'expiration. Le parcours UI/OS et le transport physique doivent
être rapportés séparément : une preuve de codec ou une fixture HTTP ne qualifie
ni un ingress public, ni un BSP ARM sans réseau/export natifs.
