# Terminal OGEN

Déverrouillez OGEN, puis ouvrez **Applications → Terminal**. Sur un clavier physique,
**Ctrl + Alt + T** ouvre la fenêtre. Si l’hôte intercepte ce raccourci, utilisez
l’icône dans OGEN. La fenêtre se déplace, se redimensionne et se réduit sur PC.
Sur mobile et tablette, touchez la ligne de saisie pour retrouver le clavier.

Pour arriver directement dans la console après déverrouillage, activez
**Paramètres → Général → Terminal après déverrouillage**. Le bureau reste le choix
initial. Le plein écran utilise le même pilote d’affichage, le même coffre et la
même politique d’accès que le bureau. Le démarrage sans écran reste hors de ce parcours.

## Premières commandes

Exécutez chaque ligne avec Entrée. Les exemples utilisent des fichiers du profil local.

```sh
help
help permissions
status
apps | grep os.
pwd
echo "Bonjour OGEN" > Documents/bonjour.txt
echo "Deuxième ligne" >> Documents/bonjour.txt
sort < Documents/bonjour.txt | head -n 2
echo 'cat ~/Documents/bonjour.txt | wc' > Scripts/exemple.ogen
run Scripts/exemple.ogen
```

La commande `>` remplace le contenu. `>>` ajoute du texte. `cp` et `mv` refusent
d’écraser la destination. `rm` retire définitivement un fichier ou un répertoire
vide. L’historique de commandes peut contenir des arguments sensibles. Évitez
d’y saisir vos secrets. L’authentification locale a son propre écran.

| Pour… | Commandes |
| --- | --- |
| Explorer les commandes | `help`, `man`, `history`, `clear`, `exit` |
| Examiner la session | `whoami`, `id`, `status`, `uname`, `uptime`, `version`, `date` |
| Examiner le matériel et le rendu | `hardware`, `cpu`, `memory`, `gpu`, `display`, `battery`, `power` |
| Gérer les documents texte | `pwd`, `cd`, `ls`, `tree`, `mkdir`, `touch`, `cat`, `cp`, `mv`, `rm`, `stat`, `share` |
| Traiter du texte | `echo`, `grep`, `head`, `tail`, `sort`, `wc`, `set`, `run` |
| Piloter la session graphique | `apps`, `open os.settings`, `close os.notes`, `ps`, `top`, `settings`, `desktop`, `terminal`, `lock` |
| Examiner les services et les droits | `service`, `network`, `wifi`, `bluetooth`, `usb`, `energy`, `permissions list`, `privacy`, `audit` |

`top` fournit un instantané. Le shell est écrit en Rust pour OGEN.
Il interprète des commandes natives et des scripts texte `.ogen`. Les binaires
Linux, les scripts Bash et les séquences de contrôle d’un émulateur VT nécessitent
d’autres interfaces.

### Syntaxe

- `X=bonjour` et `set X bonjour` créent une variable dans l’onglet. `echo "$X"`
  développe la variable. Dans `X=$HOME`, seule la valeur est développée.
  Les apostrophes gardent le texte littéral et `\` protège
  le caractère qui suit. `$HOME`, `$PWD`, `$USER` et `$?` sont fournis par le shell.
- `|` transmet une sortie texte bornée à la commande suivante. `&&`, `||` et `;`
  conditionnent ou enchaînent des commandes. Les mots développés restent des arguments.
  Si `grep` ne trouve aucune ligne, il produit un texte vide et renvoie le code
  1. Par exemple, `echo bonjour | grep absent || echo "Aucun résultat"` affiche
  le message de repli.
- Dans un script, les lignes vides et celles commençant par `#` sont ignorées.
  Les commandes interactives, les opérations administratives et les appels
  récursifs sont exclus. Une erreur arrête le script, sauf si un `||` dans la
  même chaîne prévoit un repli. Un script peut écrire dans vos documents.
  Lisez-le avant de l’exécuter. L’annulation conserve les opérations déjà validées.
- Une ligne accepte 512 octets, 32 étapes et 32 mots par étape. Un script accepte
  64 étapes. Chaque onglet possède jusqu’à 16 variables. Les échanges de texte
  entre commandes sont plafonnés à 16 Kio.

### Raccourcis

| Geste ou touche | Action |
| --- | --- |
| Ctrl + Alt + F2, Ctrl + Alt + F1 | Console plein écran, retour au bureau |
| Ctrl + Maj + T, Ctrl + W | Nouvel onglet, fermer l’onglet actif |
| Tab, ↑ et ↓, Ctrl + R | Compléter, parcourir l’historique, chercher dans l’historique |
| ← et →, Ctrl + A, Ctrl + E, Ctrl + U | Déplacer le curseur, début, fin, vider la saisie |
| Ctrl + C, Ctrl + L | Interrompre, nettoyer l’affichage |
| Ctrl + Maj + C, Ctrl + Maj + V | Copier la sélection ou la ligne, coller sans lancer de commande |
| Page précédente et suivante | Parcourir la sortie |

Le presse-papiers est local au Terminal. Les sauts de ligne et les tabulations
deviennent des espaces au collage. Si le texte dépasse la capacité de la ligne
ou contient un caractère interdit, la saisie reste intacte. Une sélection trop
longue vide le presse-papiers pour éviter de recoller une ancienne commande.
Le verrouillage retire les onglets, leurs historiques et la sélection. Les
fichiers persistants restent dans le coffre.

## Documents et applications

- `/home` correspond au profil local. Le coffre chiffre les noms et le contenu.
  Les répertoires initiaux sont Documents, Downloads, Pictures, Projects et Scripts.
  La limite de 64 entrées inclut les répertoires. Chaque document texte tient
  dans un enregistrement de 16 Kio. Les quotas du coffre s’appliquent aussi.
- `/tmp` est temporaire. Une session invitée ou sans stockage persistant utilise
  aussi un dossier personnel en mémoire. Vérifiez le mode courant avec `status`.
- `/apps/installed`, `/proc/tasks`, `/proc/uptime` et les entrées de `/sys` sont
  des projections en lecture seule. `ls /sys` liste les informations disponibles.

Pour transmettre une **copie** d’un document à une application compatible,
ouvrez-la, vérifiez son identifiant avec `apps` et sa permission `files-read`
avec `permissions list`, puis tapez `share Documents/bonjour.txt mon.application`.
La commande accepte un destinataire déjà lancé et une copie de 4 Kio au plus.
Un nouveau partage remplace le précédent. Le destinataire doit passer au premier
plan et appeler `read_shared_document` dans les 60 secondes et avant la fin
de sa permission. Une lecture, une révocation, un changement d’instance ou un
verrouillage met fin au partage.
L’application peut conserver ce qu’elle a déjà lu. Le SDK lui transmet les octets
sans chemin, sans droit de parcourir le dossier et sans modification de l’original.

## Administration

Le rôle initial est `user`. Pour une opération d’administration, entrez une
commande seule, par exemple `sudo energy on`. Vérifiez la commande sur l’écran
système, puis confirmez avec la méthode de déverrouillage locale. Chaque
autorisation concerne une opération et expire au bout de 60 secondes.
Si la demande expire pendant la saisie, OGEN efface le champ et garde l’écran de
confirmation ouvert. Appuyez sur Retour ou Échap pour retrouver le Terminal.
Un refus ou une erreur laisse la session en mode utilisateur. Les échecs utilisent le
compteur d’authentification du coffre. Le mode invité ne peut pas obtenir
cette autorisation. Il n’existe aucune session root permanente.

- `sudo permissions grant os.notes files-read 60` accorde la lecture au premier
  plan pour 60 secondes. La durée admise va de 1 à 3 600 secondes et la ressource
  doit être déclarée. `sudo permissions revoke os.notes files-read` révoque le droit.
- `sudo wifi off`, `sudo bluetooth off` et `sudo usb off` posent un coupe-circuit
  de politique. `on` lève le coupe-circuit. La disponibilité du pilote et
  l’association au réseau restent à vérifier séparément.
- `sudo service restart network` ferme les flux et permet leur réouverture à
  la demande. `sudo reboot` et `sudo shutdown` ouvrent la confirmation système
  lorsque la carte prend en charge l’opération.

## Validation et maintenance

Depuis la racine du dépôt, après `source scripts/env.sh`, utilisez `make verify-core`
pour le shell et son interface, puis `cargo test --locked --offline -p gen-runtime`
pour les droits, les changements de session et le stockage.

`make smoke-terminal` démarre QEMU sur ARM64 et PC UEFI avec des volumes jetables.
Le test attend le curseur de saisie avant de lancer le verrouillage. Le texte
des commandes précédentes reste visible pendant le traitement d’une commande.
Pour vérifier le délai réel de confirmation sur PC, utilisez
`python3 scripts/smoke_terminal.py --pc --review-timeout`. Pour le format
tablette en 1 600 × 2 560, lancez `python3 scripts/smoke_terminal.py --tablet`.
Les captures de la session de test restent dans `artifacts/terminal/`.

`python3 scripts/smoke_terminal.py --maintenance` compile la variante de laboratoire
QEMU et exerce `sudo diag memory`. Ajoutez `--pc` pour x86-64. Les diagnostics
de lecture disponibles sont `inventory`, `drivers`, `memory`, `graphics`, `storage`,
`interrupts` et `selftest`. Les builds ordinaires excluent cette commande. La
[console de développement](developpement.md) sur le port série demeure indépendante.
