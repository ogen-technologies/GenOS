# Contrat du volume système d'un périphérique

Cette bibliothèque Rust `no_std` contient la géométrie d'un volume OGEN dédié, indépendante de la carte et de l'UI. Elle n'effectue aucune I/O. Le descripteur de 128 octets lie capacité, partition GPT exacte, identifiant d'installation non secret et plage de données alignée. Son empreinte SHA3-256 vient du composant cryptographique commun. Le format d'appartenance reste indépendant du format des coffres chiffrés.

Un préfixe de 4 Kio porte le descripteur et des octets réservés nuls. Le BSP devra comparer ses huit secteurs à la politique embarquée, puis recouper la capacité et l'entrée GPT obtenues par un lecteur vérifié. Parser le descripteur, connaître un nom de partition ou constater un montage ne donne aucun droit d'écriture : le bail du pilote reste une autorité distincte, établie par l'installateur et le BSP.

La fonctionnalité `factory` prépare hors matériel une image limitée à ce préfixe et aux deux banques de contrôle du véritable `gen-storage`. Elle formate un disque logique vide en mémoire. Elle ne crée pas une copie de la taille du périphérique et n'accède à aucun disque physique. L'application de ce préfixe à une partition existante est une conversion de système de fichiers qui exige un plan de déploiement et de récupération distinct. Elle n'efface pas les anciens blocs non référencés.

Ce contrat est préparatoire. Son inclusion ne sélectionne aucun BSP, ne promeut aucun profil de recherche et ne formate aucun périphérique. Les applications, les règles de confidentialité et les coffres gen-cypher restent dans les services communs de l'OS.
