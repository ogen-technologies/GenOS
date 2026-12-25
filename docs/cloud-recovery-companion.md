# Compagnon Cloud et secours personnel

`gen-app-tool` fournit un compagnon Rust pour le PC de confiance de l’utilisateur.
Il ouvre uniquement des images régulières fermées, sous verrou Linux OFD
compatible avec les verrous QEMU. Liens symboliques, fichiers spéciaux, secrets
non privés et remplacements de sorties sont refusés. Les fichiers sont créés0600
puis synchronisés avec leur répertoire. Aucun coffre personnel n’entre dans les tests.

## Cérémonie locale

Compiler avec `source scripts/env.sh` puis `cargo build --locked --offline -p gen-app-tool`.
Fermer complètement QEMU avant d’ouvrir son disque. Les mots de passe sont des
octets sur stdin,12 à128 au maximum ; jamais une commande, un historique ou une
variable d’environnement. Un terminal direct est refusé. Exemple avec saisie cachée :

```python
import getpass, subprocess
subprocess.run(
    ["target/debug/gen-app-tool", "recovery-kit-create", "profil.img",
     "https://cloud.exemple", "personnel.ogenkit", "secret-personnel.separe"],
    input=getpass.getpass("Phrase du profil : ").encode(), check=True,
)
```

Le kit contient capsules chiffrées, clés publiques, empreintes, checkpoint et
signature. Le second fichier contient le code personnel32 octets avec contrôle
de saisie ; le conserver dans un lieu séparé du kit. La racine locale et les clés
privées n’en sortent pas. Conserver aussi l’ancre propriétaire SHA3-256 depuis
l’appareil initial autorisé, hors de la seule réponse du serveur. Perdre tous
les appareils et ce secret rend les clés irrécupérables par le serveur.

```text
recovery-kit-create <image-fermée> <origine-https> <nouveau-kit> <nouveau-secret-séparé>
recovery-kit-export <image-fermée> <nouveau-kit>
recovery-kit-verify <image-fermée> <kit> <secret-séparé>
recovery-kit-import <nouvelle-image> <kit> <secret-séparé> <origine-https> <ancre-propriétaire>
recovery-kit-status <image-fermée>
recovery-kit-abandon <image-fermée> <empreinte-kit-attendue>
```

Créer exporte puis relit les fichiers, importe le canary dans un coffre indépendant
jetable, ferme/remonte ce coffre et vérifie son empreinte. L’image d’import
explicite emploie un nouveau mot de passe et reste Guest ; ouvrir un kit
n’authentifie jamais un compte Cloud. Après interruption entre création du secret
et export du kit, conserver le secret créé et utiliser l’export/relecture explicites,
sans régénérer silencieusement un nouveau secret.

La commande de statut fournit l’ancre publique depuis le profil autorisé. Si
l’écriture du secret a échoué, l’abandon compare l’empreinte attendue et retire
uniquement une cérémonie jamais vérifiée/publiée. Le Runtime ne peut ajouter son
récepteur de secours à une clé de portefeuille avant cette vérification ; les
clés existantes restent intactes. Un kit vérifié, publié ou utilisable pour ces
enveloppes ne peut pas être abandonné par cette commande.

## Admission et reprise distante

```text
cloud-sign-in <image-fermée> <origine-https> <CA-PEM> <alias> <register|login>
cloud-key-create <image-fermée> <origine-https> <CA-PEM> <alias> <mlkem|mldsa|xgen>
cloud-retry <image-fermée> <origine-https> <CA-PEM> <alias>
cloud-recover <image-fermée> <origine-https> <CA-PEM> <alias> <kit> <secret-séparé> <ancre>
cloud-enroll <image-propriétaire-fermée> <image-cible-fermée> <origine-https> <CA-PEM> <alias> <fichier-mot-de-passe-cible0600>
cloud-enroll-resume <image-propriétaire-fermée> <image-cible-fermée> <origine-https> <CA-PEM> <alias> <fichier-mot-de-passe-cible0600>
```

La connexion utilise les preuves ML-DSA du Runtime. Le kit vérifié en attente est
publié avec sa preuve RecoveryAuth lors d’une connexion. L’enrôlement exige deux
profils indépendants, la signature candidate et l’approbation du propriétaire
sur le même challenge canonique. Les clés transférées gardent empreinte,
validité et libellé. Les approbations publiques historiques sont vérifiées depuis
les clés déjà approuvées localement ou l’ancre du kit ; une clé publique fournie
sans preuve par le serveur ne constitue pas une nouvelle autorité.

Après perte de la réponse d’approbation, la reprise explicite exige une nouvelle
connexion valide de chacun des deux appareils au même compte. Elle ne rejoue
pas une approbation expirée et vérifie les enveloppes déjà transférées au lieu
de les renouveler encore. Une mutation de portefeuille incertaine doit d’abord
être réconciliée par `cloud-retry`.

La récupération vérifie origine/ancre du kit, prouve le secours et la nouvelle
clé, puis effectue une connexion. Les anciens appareils sont révoqués. Elle
reprend les clés portables actives et admissibles, réenveloppe les DEK pour le
nouveau récepteur et le secours, les importe, puis ferme/remonte le coffre cible
et vérifie les empreintes. Une erreur interrompt la commande et ne prétend pas à
une restauration complète. Révoquer un accès ne rappelle pas un matériau déjà copié.

Le journal de mutation est durable, chiffré et lié au compte. Une réponse perdue
après commit laisse un résultat incertain. `cloud-retry`, action explicite,
retrouve le reçu ou renvoie les mêmes octets/identifiant, vérifie l’audit puis
retire le journal. Les autres mutations refusent de passer par-dessus cet état.

Le transport utilise l’exécutable fixe `/usr/bin/curl`, sans curlrc, proxy
d’environnement, redirection, retry automatique ni option `insecure`. La
configuration sensible passe par stdin, jamais argv/env ; ses fichiers temporaires
bornés sont privés et nettoyés. CA explicite, TLS1.3, vérification du nom et des
dates du certificat. Requête17s maximum, réponse64 Kio ; le journal conserve14 Kio
de JSON. Le fils est terminé et attendu en cas d’erreur/abandon du propriétaire Rust.

Le format historique v1 nécessite une migration explicite avant reprise portable.
L’UI native propose aussi historique vérifié, versions, enrôlement approuvé,
partage clé par clé et import local explicite ; voir le
[parcours natif](cloud-native-wallet.md). Le wizard natif de fichiers/secours,
la rotation assistée du kit, le partage entre comptes et la transparence externe
ne sont pas annoncés comme livrés. Un BSP sans média ou transport opérationnel
reste indisponible. Le compagnon Linux et QEMU sont qualifiés séparément des
périphériques physiques et ne flashent aucun matériel.

Un coffre contenant une application PC x86 reste récupérable par le compagnon
sans nouveau sélecteur de cible : le montage des données ne lance aucune
application. Le contexte ARM historique continue de refuser l’exécution du
paquet étranger, sans réécrire le volume lors de ce refus.
