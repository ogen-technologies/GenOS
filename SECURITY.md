# Signaler un problème de sécurité

OGEN OS est expérimental. Les mainteneurs traitent en priorité les problèmes reproductibles sur la branche principale. Aucune durée de support de version ou de matériel n’est garantie. Utiliser des données fictives dans une machine virtuelle isolée pour reproduire un défaut.

## Transmettre le minimum en privé

Sur le dépôt GitHub du projet, ouvrir **Security → Advisories → Report a vulnerability** si le signalement privé est activé. Suivre la [procédure GitHub](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately). Si le bouton manque, demander aux mainteneurs d’activer un canal privé dans une issue neutre, sans décrire la vulnérabilité.

Indiquer la révision, le composant, l’architecture, l’impact observé et une reproduction minimale avec des données synthétiques. Préciser s’il existe un risque de perte de données ou de blocage du démarrage. Attendre la coordination avec les mainteneurs avant toute divulgation publique.

**Ne jamais joindre** un coffre, une clé ou un schéma de récupération, un secret de serveur, un jeton npm, un identifiant unique, une capture brute du Device Lab ou une image de partition. Relire les journaux et les images avant transmission, même par un canal privé.

## En cas d’incident de démarrage

Conserver le journal et les sauvegardes localement. Suspendre les essais et suivre la [procédure de secours](docs/device-safety.md) correspondant à l’appareil. Une interruption de communication ne justifie ni un nouvel envoi automatique ni le formatage du stockage.
