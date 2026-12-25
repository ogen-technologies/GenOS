# Laboratoire du périphérique

Compléter ce guide dans le dossier de la carte précisément identifiée.
Les règles communes sont dans [OGEN Device Lab](../../tools/device-lab/README.md).

## Identité et variantes

Documenter carte, SoC, révision, dalle et contrôleurs vérifiés. Distinguer noms
commerciaux, déclarations du système installé et mesures natives. Ne publier
aucun identifiant privé.

## Prérequis et état

Lister les transports disponibles, leurs droits nécessaires, les sauvegardes
vérifiées et les jalons de `porting.json`. Une capacité inconnue reste inconnue.

Appliquer les [admissions communes](../../docs/device-safety.md) : inventorier,
mesurer recharge/alimentation sous le système de référence, vérifier le secours
physique, puis qualifier les essais bornés et la restauration. Ne pas lancer de
diagnostic en remplaçant le dernier chemin de récupération qui fonctionne.

Documenter séparément les seuils électriques de cette carte, la provenance et
fraîcheur de leurs mesures, les comportements câble présent/absent et les
conditions où un redémarrage est refusé. Un pourcentage n'est pas une preuve
de recharge. Conserver les résultats par unité dans
`state/devices/<identifiant>/qualification/<empreinte-unité>/`.

## Mesures et calibration

Créer une [campagne par unité](../../docs/device-campaigns.md), attacher l’inventaire
complet et conserver ses révisions. Un nom commercial ne doit pas fusionner les
résultats de deux unités ou révisions différentes.

Un `campaign_inspector` éventuel appartient au BSP et s’enregistre dans le code de
`devices/support/lab_adapters.py`. Il relit hors ligne les mesures brutes, leur
image/session/unité, les erreurs ultérieures et le journal de retour. Couvrir par
des tests capture étrangère ou corrompue, succès suivi d’échec et interruption.
Ne pas copier le décodeur ou les séquences de registres d’une autre famille de GPU.

Documenter seulement les méthodes enregistrées pour cette carte : commandes,
gestes, durée, portée des lectures/écritures et critères de validation. Relier
chaque résultat à ses preuves et à la session privée correspondante.

## Installation et reprise

Lier `INSTALLATION.md` lorsqu'un adaptateur qualifié existe. Décrire le journal
à reprendre et les commandes exactes après interruption. Les procédures de
boutons physiques et les partitions spécifiques restent dans ce dossier.

Avant conversion des données ou installation permanente, qualifier sur l'image
exacte recharge native, protections, arrêt/réveil, maintenance sans l'UI et repli
après échec. Conserver une image de retour compatible avec le volume natif.
Tester les interruptions de l'hôte, réponses perdues et transactions interrompues
sur modèles/volumes jetables. La restauration ne doit pas dépendre d'une nouvelle
compilation, d'un secret de coffre ou du démarrage de l'application Paramètres.

Enregistrer un `safety_evaluator` seulement après implémentation du vérificateur
de mesures brutes. Documenter les critères de chaque preuve, sa portée et les
événements qui l'invalident. Sans vérificateur, l'admission reste fermée ; aucun
succès d'émulation ou case cochée ne doit servir de remplacement.

## Limites et prochaines étapes

Distinguer code testé sur hôte, validation native, installation observée et
qualité de production. Les résultats QEMU ne deviennent pas des preuves matérielles.
