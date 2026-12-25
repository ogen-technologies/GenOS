# Qualification avant modification d'un périphérique

Device Lab sépare désormais **capacité du code**, **preuve matérielle** et
**admission d'une opération**. Un noyau compilé, un écran OGEN visible ou un
transfert accepté ne permettent pas de conclure que l'appareil peut être laissé
sous OGEN de façon permanente. L'installation doit préserver la possibilité de
recharger et de récupérer l'appareil lorsque le candidat ne démarre plus.

Les règles communes sont dans `devices/support/safety.py`, leur raccordement
hôte dans `lab_safety.py`. Le BSP conserve les seuils électriques, registres,
procédures physiques et interprétations des mesures. QEMU reste indépendant.

## Ordre de travail obligatoire

1. **Inventaire sans modification.** Identifier l'unité et sa révision réelle,
   le firmware, les partitions et les protections de démarrage. Conserver les
   fichiers nécessaires au retour et vérifier qu'ils sont lisibles. Ne pas
   confondre empreintes, sauvegardes complètes et restauration réellement testée.
2. **Alimentation et secours sous le système de référence.** Mesurer la recharge
   effective et la stabilité, qualifier les chemins de secours avec et sans
   câble. Le pourcentage affiché, un câble détecté ou une lecture Fastboot
   ancienne ne prouvent ni un courant de charge ni une réserve suffisante.
3. **Premier essai en RAM si le chargeur le permet.** Borner ressources, durée et
   arrêt, préserver le stockage et les firmwares. Vérifier avant l'entrée les
   preuves de l'unité et une observation électrique récente.
4. **Écriture temporaire uniquement après qualification du retour.** Exercer
   et relire la restauration de l'image connue, conserver un secours indépendant
   du candidat et ne jamais remplacer le dernier chemin qui fonctionne. Le
   retour est qualifié avant le candidat pour éviter un prérequis circulaire.
   Un appareil sans RAM boot ni emplacement réversible reste bloqué tant qu'une
   stratégie de récupération propre à sa carte n'est pas établie.
5. **Qualification native complète.** Mesurer recharge en fonctionnement,
   écran éteint et mode charge, protections thermiques/électriques, arrêt,
   réveil, redémarrage et accès de maintenance. Faire un essai prolongé avec
   suivi de tension/température et tester le repli après échec de démarrage.
6. **Installation permanente ou migration de données.** Autoriser seulement
   l'image qualifiée et son retour compatible. Le contrôle a lieu **avant**
   l'initialisation destructive du volume, puis à nouveau au démarrage permanent
   et à chaque mise à jour. L'ancien OS ne doit pas monter des données OGEN
   incompatibles pour servir de prétendu secours.

Les coupures de stockage sont d'abord injectées dans les modèles et volumes
jetables. Ne pas décharger volontairement une batterie, couper l'alimentation
pendant une écriture de firmware ni corrompre le dernier secours pour vérifier
une protection. Les essais physiques utilisent un environnement récupérable
défini par la carte, des critères mesurés et une réserve électrique suffisante.

La publication d'un journal de diagnostic pendant l'exécution garde un coût
borné indépendamment de la taille de son historique, particulièrement sous
IRQ masquées. La copie complète d'un historique appartient au snapshot terminal.
Une mise à jour partielle conserve son format et son ordre de publication ;
les tests comparent ses octets au snapshot complet, y compris après saturation
et changement de session. Les compteurs de travail et de temps restent publics
et ne prélèvent aucun contenu de service, secret ou pixel privé.

## Trois admissions cumulatives

| Niveau | Exigences supplémentaires |
| --- | --- |
| `ram-trial` | Identité liée, sauvegardes lisibles, recharge de référence, accès physique au secours, image bornée, état courant sans opération incertaine et réserve mesurée |
| `write-trial` | Secours indépendant, restauration exercée, retour compatible, frontières de stockage et reprise après interruption de l'hôte |
| `permanent` | Recharge et protections natives, cycle arrêt/réveil, maintenance sans UI, transactions éprouvées par coupures simulées, repli autonome, coffre protégé et essai prolongé |

L'admission manque si un seul prérequis du niveau ou des niveaux précédents
échoue. Les lecteurs et préparateurs hors ligne restent disponibles.

```sh
python3 tools/device-lab/main.py safety --device "$DEVICE_ID"
python3 tools/device-lab/main.py safety --device "$DEVICE_ID" \
  --serial "$DEVICE_SERIAL" --image "$CANDIDATE_IMAGE" --rollback "$KNOWN_RETURN_IMAGE"
```

Cette commande ne touche pas USB. Elle retourne 2 si l'installation est bloquée
et décrit les prérequis de chaque niveau. Elle ne crée pas de permis de flash.
L'atelier affiche ces mêmes exigences et désactive les essais physiques quand
aucun vérificateur couvrant ce parcours n'est enregistré. Un vérificateur
limité aux diagnostics GPU ne peut pas activer une calibration ou un essai de
stockage. Le véritable contrôle reste
dans les fonctions d'exécution, y compris les scripts de carte appelés directement.

La collecte locale, lorsqu'un adaptateur la fournit, est distincte :

Pour l'historique de maintenance T40, l'évaluation parcourt toujours au plus
256 entrées locales, sans liens symboliques, avec un maximum de 64 Kio par
journal. Elle valide tous les journaux, mais ne retient que les deux plus
récents pour chacune des trois catégories de preuve : au plus six objets au
lieu de 128. Le second permet de rejeter une égalité de dates ; un échec récent
reste prioritaire sur un ancien succès. Aucun fichier ni reçu n'est supprimé
ou réécrit. Le pire cas de lecture devient 16 Mio au lieu de 8 Mio lorsque
toutes les entrées sont des journaux, hors cadence graphique et sans accès USB.
La borne de 256 entrées reste stricte et son dépassement échoue. Cette sélection
bornée évite de bloquer au 129e journal uniquement pour conserver en mémoire
un historique complet ; relever une capacité résidente ou masquer des archives
n'est pas nécessaire. Les tests couvrent la borne entière, les erreurs anciennes,
les échecs récents, les égalités et les liens interdits.

```sh
python3 tools/device-lab/main.py qualify-local --device "$DEVICE_ID" \
  --serial "$DEVICE_SERIAL" --journal "$INSTALL_JOURNAL" --plan "$PROBE_PLAN"
```

Elle relit les fichiers et contrôles du candidat, conserve un reçu privé et ne
contacte pas USB. `safety` relit ensuite les sources de ce reçu, l'image exacte,
son retour et le journal courant. La date et la politique d'origine sont
conservées ; un journal devenu incertain invalide le reçu. Les faits matériels
restent absents jusqu'à leur mesure par un collecteur propre au périphérique.

L'option `--reference-observation` permet à un adaptateur qui la prend en charge
de relire un résultat brut déjà collecté. Son interprétation et ses limites
appartiennent à la carte. Elle ne lance aucune mesure, ne renouvelle pas la date
de l'exécution physique et ne qualifie pas les autres exigences par transitivité.

Pour le retour Recovery du T40, la date d'exécution du collecteur doit appartenir
à l'aller-retour de maintenance observé. La transcription ultérieure de son
tableau peut être reçue après le retour en Fastboot : sa date ne devient jamais
une nouvelle mesure physique. Le résultat complet reste lié à la session, au
paquet, à l'unité et à l'empreinte du BOOT, avec une exécution résolue ; une
requête encore en attente ou une lecture extérieure à cet aller-retour échoue.
Cette distinction évite de refaire une lecture seulement parce que sa photo
est transcrite plus tard. La réinterprétation du contrat hôte précédent conserve
les dates et octets d'origine et exige l'empreinte exacte de tous les collecteurs,
transports et outils de restauration inchangés. Elle ne qualifie aucun nouveau
candidat ni aucune réserve fraîche. Son coût est un hachage local borné des
sources, hors USB et hors rendu ; les bornes des journaux restent identiques.
Les tests couvrent la transcription tardive, les dates physiques conservées,
l'expiration, le retour antérieur à l'exécution, la requête non résolue et le
refus d'une réinterprétation si les collecteurs, l'unité ou le retour changent.

## Preuves et extension à une nouvelle carte

`lab_adapters.Adapter.safety_evaluator` reçoit un `lab_safety.Request` et la
racine du dépôt. Il retourne une `safety.Qualification` uniquement après
relecture et validation des mesures/journaux propres à la carte. Le vérificateur
est du code revu, enregistré explicitement ; un JSON d'inventaire, une option
`--force`, un succès visuel ou une case cochée ne peuvent pas le créer.

Son contrat est **lecture locale uniquement**. La collecte physique est une
action séparée de l'adaptateur, avec sa sélection USB et son verrou habituel.
La qualification doit vérifier les mesures brutes, leurs bornes, la session,
le transport, les critères de réussite et les échecs plus récents. Copier un
champ `passed: true` n'est pas une implémentation de ce contrat.

Les preuves normalisées résident dans :

```text
state/devices/<carte>/qualification/<empreinte-unité>/
```

Chaque preuve porte son empreinte de contenu, une session, une date UTC et la
version de politique, ainsi que la liaison unité/firmware/contrat de carte.
Le vérificateur relit cette version depuis la preuve ; il ne doit pas remplacer
une ancienne version par la valeur courante. Le contrat de carte couvre aussi
la révision des collecteurs et des outils de restauration. La portée `image` ajoute l'image exacte ;
`rollback` ajoute le retour exact ; `transition` lie les deux. Les faits propres
à l'unité peuvent être réutilisés pour une nouvelle image, pas les tests de ses
pilotes. Un changement de firmware ou de contrat invalide les anciennes preuves.

La politique borne les preuves à 128 entrées et chaque fichier à 1 Mio, refuse
les chemins étrangers, liens symboliques et fichiers modifiés. Les images
analysées sont limitées à 128 Mio et hachées par blocs de 64 Kio. Une extension
de ce budget demande une justification propre au format concerné.

Les observations électriques courantes expirent après 120 secondes ; la
recharge de référence et l'essai prolongé après 24 heures ; les autres preuves
après sept jours. Un événement invalidant annule immédiatement la preuve, même
avant l'échéance. Une date future, une ambiguïté ou un résultat non booléen est
refusé. Les limites de courant/tension ne sont jamais copiées d'une autre carte.

Le vérificateur doit publier les blocages courants dans `Qualification.blockers`
(restauration en attente, alimentation instable, transport incohérent, etc.).
Il ne doit jamais retenir une ancienne réussite en ignorant un échec ultérieur.
Les incertitudes informatives ont un champ distinct `Qualification.advisories`
(32 codes au maximum, 96 caractères chacun), également publié dans le rapport.
Un avertissement ne satisfait aucune exigence, n'efface aucun blocage et ne
prolonge aucune preuve. Seul le vérificateur revu de la carte peut distinguer
un défaut, une information manquante indispensable et une incertitude compatible
avec une opération précisément bornée. Une précision de régulation n'est pas
automatiquement une limite applicable aux mesures d'un autre capteur.
L'hôte et le code des vérificateurs restent de confiance ; ces reçus ne sont
pas une attestation cryptographique du matériel.

L'admission dépend des preuves effectivement enregistrées pour chaque unité et
chaque image. Sur l'exemplaire MT6763 suivi, le candidat GPU `09` a satisfait
l'admission permanente le 12 novembre 2026, après recharge native, essai prolongé
et secours autonome. Les défauts interactifs signalés après son installation
restent ouverts dans son [suivi GPU](../devices/mt6763-tablet/GPU.md). Ce résultat
ne qualifie ni une autre image ni un autre appareil ; une compilation et une
observation d'écran ne remplacent toujours pas les preuves exigées.

## Interruption et récupération

Une réponse perdue, un câble retiré ou l'arrêt du PC ne signifient pas que
l'écriture n'a pas eu lieu. Le journal garde l'intention et l'image de retour
avant le transfert ; il reste en attente jusqu'au niveau de vérification prévu.
Ne pas enchaîner automatiquement les essais ni réduire les seuils pour les forcer.

Les nouvelles admissions ne s'appliquent **pas** à la restauration d'une image
déjà réservée par le journal. Les contrôles existants d'unité, d'empreinte, de
géométrie, de propriété des données et de protection du chargeur restent actifs.
Une nouvelle qualification manquante ne peut ainsi supprimer le dernier accès
à la reprise. Aucun mode de restauration n'accepte une image arbitraire.

Les tests hôte couvrent le refus avant USB, l'initialisation de données, les
mises à jour, les réglages de charge temporaires, les preuves périmées/étrangères,
les échecs récents et la restauration encore accessible. Ils n'établissent pas
la disponibilité du secours sur une future carte. Une panne électrique ou un
firmware défectueux reste possible ; le laboratoire doit refuser une installation
dont les risques connus ne sont pas maîtrisés.

## Publication et mise à jour système

Une signature de version globale, son canal `stable` ou le succès du parcours
QEMU ne constituent pas une admission de flash pour une unité. Les dossiers de
calibration, d’alimentation et de secours ne sont pas envoyés au serveur de
publication. Leurs propriétaires et dates de validité restent ceux de ce document.

La [référence OTA](system-releases.md) exige un stockage à retour indépendant,
une image inactive vérifiée et un consentement distinct du téléchargement. Un
BSP sans réseau OGEN, heure fiable, provisionnement séparé ou mécanisme de retour
qualifié conserve son chemin USB existant. Les nouveaux workflows du Lab ne
peuvent pas supprimer une restauration déjà requise ni répéter une écriture
dont l’issue est incertaine.
