# Qualification du volume OGEN

Ce composant de laboratoire Rust `no_std` utilise directement `gen-storage` et `gen-crypto` (gen-cypher v7). Le BSP lui remet un `BlockDevice` déjà borné et un nonce de session. Il monte uniquement un volume vide préformaté sur l'hôte, crée un coffre, commet deux générations chiffrées et authentifie la dernière après remontage. Les associations avec un autre objet ou une autre révision doivent être rejetées.

Le composant emploie un identifiant public réservé au test. Il n'installe aucun compte ni identifiant utilisateur. Le KDF réel Argon2id reste à 32 Mio et trois passages. Aucune clé, donnée déchiffrée ou récupération n'est exportée dans le journal du BSP.

`tools/device-lab/volume-tool` utilise le même composant pour vérifier l'image relue après un reset matériel. Le transport et la propriété de l'étendue appartiennent au fournisseur Device Lab ; ce composant ne découvre ni partition ni contrôleur. La composition normale de l'OS et les réglages utilisateur restent dans les services communs existants.

Le test de la T40 réserve un fichier immuable de 1 Mio avec deux gardes de 4 Kio ; il ne transfère pas la propriété de sa partition au système OGEN. Une qualification réussie après reset ne prouve pas la résistance à une coupure d'alimentation.
