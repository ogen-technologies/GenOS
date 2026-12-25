# Transport de rapports natifs du laboratoire

`ogen-lab-protocol` est une bibliothèque Rust `no_std`, sans dépendance,
allocation, `unsafe` ou connaissance d'un appareil. Elle décrit l'énumération
USB minimale et les lectures d'un rapport public figé. Elle n'est liée qu'aux
images de laboratoire qui l'activent explicitement. Ce n'est pas un service
USB de l'OS installé.

Le BSP fournit le contrôleur USB, l'alimentation, les délais et le retour au
chargeur. Le protocole conserve l'état des transferts ; il ne touche aucun
registre. Le lecteur PC commun est `devices/support/lab_usb.py`. Le choix du
port physique et la session complète préparée sont obligatoires ; aucun choix
du premier périphérique trouvé n'est permis.

Le collecteur hôte conserve aussi la chronologie sysfs du port sélectionné.
Sous Linux, il relève en complément les erreurs d'énumération du journal noyau,
y compris lorsqu'un descripteur invalide empêche l'apparition dans sysfs. Cette
lecture facultative est bornée à 3 secondes, 64 Kio et 64 événements ; les noms,
numéros de série et événements d'autres ports ne sont pas conservés. Un journal
inaccessible ou une fenêtre d'horloge invalide reste explicitement indisponible
et n'empêche pas la restauration. Ce sont des observations du PC, jamais une
preuve d'exécution native ni un reçu de la session.

### Droits USB sur le PC Linux

La permission Fastboot du constructeur ne s'applique pas nécessairement au VID/PID
de laboratoire. Le lecteur distingue `libusb -3` (accès refusé) des erreurs de
protocole ; une énumération réussie ne garantit pas l'ouverture par l'utilisateur.

Le helper autonome [`lab_usb_access.py`](../support/lab_usb_access.py) peut accorder
un accès temporaire, après authentification administrateur, au seul port et aux
sessions complètes des images préparées. Il ne modifie aucune règle udev et ne
fait aucun transfert USB. L'accès concerne uniquement les nœuds caractères USB
OGEN correspondants, rendus accessibles au seul utilisateur désigné ; il restaure
les permissions des inodes ouverts en fin d'essai et refuse les ACL préexistantes.
Un chemin réutilisé après déconnexion n'est jamais restauré à la place de l'inode
initial. La session est une sélection explicite, pas une attestation matérielle.

```sh
# Après préparation, avant de lancer le diagnostic dans un autre terminal :
sudo /usr/bin/python3 -I devices/support/lab_usb_access.py \
  --port "$USB_PHYSICAL_PORT" --session "$PREPARED_SESSION" \
  --uid "$(id -u)" --seconds 300
```

Jusqu'à huit `--session` explicites sont acceptées dans une fenêtre maximale de
600 secondes. Ne pas exécuter l'ensemble du laboratoire en root. Aucun mot de
passe ne doit entrer dans les journaux ou rapports du projet. Le helper ne se
lance jamais automatiquement à la découverte d'un périphérique.

| Requête de contrôle IN | Paramètres | Réponse |
| --- | --- | --- |
| `0xc0 / 0x50` | valeur/index nuls, longueur 32 | `OGENLAB1`, longueur LE32, CRC32 LE32, session de 16 octets |
| `0xc0 / 0x51` | valeur = offset dans le rapport, index nul, longueur 1–512 | tranche exacte du rapport public |

Le rapport reste limité à 16 Kio. Le transport utilise uniquement EP0, par
paquets de 64 octets, et n'accepte aucune écriture de données. Il n'expose pas
de mémoire physique, de commandes, de clés ou de pixels applicatifs. Le lecteur
vérifie la session avant les données, les bornes, le CRC, le format de trace,
puis relit les métadonnées pour exclure un changement de rapport. Ces preuves
ne constituent pas une attestation cryptographique du matériel.

La limite du lecteur découle de cette enveloppe : 12 octets d'en-tête et des
enregistrements ASCII fixes de 78 octets, soit 209 enregistrements au maximum.
Elle n'est pas la capacité du journal d'une carte. L'ancien plafond hôte de
128 rejetait les lots natifs plus grands pourtant contenus dans les 16 Kio.
Les BSP doivent vérifier le journal plein, son encodeur Rust et ce lecteur
ensemble dans les contrôles d'image, en plus des tests de chaque composant.

Après contrôle de la session, de la longueur, du CRC et de la stabilité du
rapport, le lanceur peut conserver une capture **avant** le décodage des
enregistrements. Son fichier JSON/base64 reste borné à 32 Kio, lié par empreinte
au journal de la tentative. Les octets reçus ne qualifient aucune capacité.
Une erreur de décodage laisse la restauration se terminer, puis permet une
réanalyse locale sans USB. Les réponses tronquées ou dont le CRC change ne
deviennent pas des captures complètes réutilisables.

Le PID **1209:0001 est réservé aux essais privés** et n'est pas unique. Il ne
doit jamais équiper une version distribuée, vendue ou fabriquée ; voir la
[règle du propriétaire de cet identifiant](https://pid.codes/1209/0001/).
La session sert aussi de numéro de série USB temporaire, sans publier
l'identifiant physique de l'utilisateur.

La réservation mémoire comprend un rapport existant emprunté et moins de
256 octets d'état protocolaire, sans file dynamique. Le BSP peut figer sa copie
sur la pile de démarrage avant l'ouverture des services utilisateurs. Aucun
polling USB ni calcul de CRC ne doit entrer dans un rendu ou une interruption.

```sh
source scripts/env.sh
cargo test --manifest-path devices/lab-protocol/Cargo.toml \
  --target-dir target/device-probe/port-contracts --offline
python3 -m unittest discover -s scripts -p 'test_device_lab_usb.py'
```
