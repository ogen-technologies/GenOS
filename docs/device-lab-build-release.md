# Raccord build/export/release au workflow Device Lab

Le workflow durable actuel exécute `campaign.refresh`, `campaign.prepare`,
`campaign.collect`, `campaign.native`, `campaign.reconcile` et
`operator.observe`. Il n'exécute pas encore une chaîne de compilation ou de
publication. Les commandes directes de compilation, package, bundle PC et
release sont utilisables ; ce document décrit le raccord restant, sans annoncer
un orchestrateur déjà livré.

Le raccord minimal doit conserver les propriétaires existants :

| Action typée à ajouter | Entrée figée | Propriétaire et résultat |
| --- | --- | --- |
| `survey.analyze` | Référence de capture vérifiée | `discovery.analysis`/`planning`, rapport et plan sans transport |
| `target.resolve` | ID de BSP explicitement sélectionné, variante, affichage | `recipe.resolve_recipe`, recette ; un profil research reste bloqué |
| `target.build` | Recette et identité complète des sources/configuration | `build.build`, image et provenance existantes |
| `target.check` | Références exactes image/provenance/BSP | `check_elf` et contrôles enregistrés ; inspection PC du bundle via `pc_bundle` |
| `target.export` | Même image/provenance vérifiées | `artifacts.package` ARM ou `pc_bundle.export` PC, artefact immuable |
| `release.register` | Référence d'artefact et séquence explicite | `lab_releases`, reçu de bibliothèque ; aucune promotion implicite |

Fichiers à faire évoluer : `lab_contracts.py` pour un sujet artefact distinct
du sujet campagne/unité actuel ; `lab_workflow.py` pour le dispatch fermé vers
ces propriétaires ; `lab_workbench.py` pour l'état et les reçus. Les données de
tâche doivent contenir des valeurs typées et références hachées, jamais une
commande shell, un chemin d'exécutable ou une permission USB. Les tâches
d'observation/écriture matérielle gardent leur classe et leurs admissions.

Un inventaire de PC physique ne sélectionne jamais automatiquement le BSP QEMU.
La résolution nécessite une composition revue ; les pilotes inconnus restent
des travaux explicites. La compilation partage son verrou/cache existant,
sans nouveaux `target/` par sous-tâche. Les quatre slots offline actuels ne
doivent pas contourner le propriétaire unique d'une recette ou du cache
userspace. Source modifiée pendant build : refus sans publication de provenance.

Chaque reçu fige les entrées, le propriétaire, sa version de contrat, les
sorties hachées et son issue. Une reprise réutilise seulement un reçu dont
toutes les références restent exactes ; elle ne relance pas une opération
commencée sans réconciliation. Signature, choix d'autorité, consentement et
promotion restent des actions distinctes, jamais déduites d'un build réussi.

Tests requis : Graphe et classe d'action falsifiés, recherche bloquée,
duplication/concurrence d'une recette, mutation de source, sortie remplacée,
interruption avant/après reçu, cache réutilisé sans transport, ancien paquet
sélectionné explicitement, version/ISA/BSP mélangés et aucune acquisition
USB/flash depuis une action offline. Ces tests réutilisent les propriétaires
et fixtures existants ; aucun nouveau scénario matériel n'est nécessaire.
