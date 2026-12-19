# Client Matrix — cahier des charges v0.1

**Statut : brouillon à valider avant tout développement.**

## Objectif
Un client Matrix convivial pour un usage quotidien sur un serveur Matrix. Il doit donner la même impression de fluidité au clavier et à la souris : retrouver un salon, identifier l’auteur au premier coup d’œil et suivre un fil sans perdre sa place. Les correspondants peuvent continuer à utiliser leur client Matrix habituel.

## Expérience attendue
- **Vue principale autonome** : tous les salons rejoints et les conversations directes, indicateurs de non-lus et recherche rapide. On ouvre un salon et on répond depuis cette vue. « Tous » désigne la liste des conversations, pas une timeline qui mélange leurs messages.
- **Un salon visible à la fois** : avatars et noms lisibles, historique, champ de rédaction. Souris et raccourcis découverts à l’écran ; aucun mode Vim obligatoire. Ne pas imposer de volet latéral pour lire un fil.
- **Fils dans la conversation** : afficher le nombre de réponses sous le message parent. Le bouton déplie les réponses et leur champ de rédaction sous le parent ; les messages suivants descendent. Afficher l’activité des fils anciens sans détourner le défilement. Les réponses sont des fils Matrix standard.
- **Onglets Rex à la demande** : action « Ouvrir dans un onglet Rex » depuis la vue principale. Si ce salon est déjà ouvert, sélectionner son onglet. La vue principale reste utilisable. Fermer l’onglet ne quitte pas le salon ; brouillon et non-lus cohérents entre les vues, position de lecture conservée dans chaque vue.
- **Notifications** : une seule alerte par mention ou DM éligible, même lorsque le même salon est visible dans deux vues. Ne pas inclure le texte d’un message dans l’aperçu par défaut. La livraison lorsqu’aucune vue n’est ouverte reste à qualifier.

## Connexion et architecture
- Un serveur et un compte pour le premier périmètre. La collaboration ne nécessite pas que le client se connecte à un second serveur.
- SSO dans le navigateur système, puis retour dans le client. Vérifier la réutilisation de la session lorsque l’IdP l’autorise et tester la clé matérielle ou la passkey sur un compte de test. Qualifier le mode d’authentification effectif sans changer le serveur.
- **Hypothèse à valider** : un service local détient la session Matrix et synchronise une seule fois ; la vue principale et les onglets deviennent des vues du même état. Rex apporte les onglets et, si retenu, des notifications ; pas de dépendance à Rex pour le protocole Matrix.
- Pas d’Electron. Le rendu de la vue principale reste ouvert : interface graphique légère, ou TUI enrichie si un essai démontre qu’elle est vraiment conviviale (avatars, souris, rédaction et captures). Le terminal façon iamb n’est pas le résultat attendu.
- Réutiliser un SDK Matrix maintenu. Ne pas inventer de chiffrement ; protéger les données locales, ne pas journaliser les secrets ou le contenu des messages, ne rien synchroniser vers un autre hôte par défaut.

## Critères d’acceptation pour le premier pilote
1. Ouvrir A dans la vue principale, l’ouvrir dans Rex puis répéter l’action : un seul onglet dédié ; fermer l’onglet ne quitte pas A. Passer dans B puis revenir sur A conserve le brouillon.
2. Poster une question, puis un autre sujet ; recevoir une réponse tardive au premier message. Le dépliage intercale la réponse sous la question, sans dupliquer la réponse ni voler la position de lecture. Element voit le même fil et ses réponses.
3. Depuis une session de test locale, terminer le SSO dans le navigateur et retrouver le bon compte. Vérifier séparément la lecture d’un salon chiffré et la vérification/récupération du nouvel appareil.
4. Recevoir une mention dans un salon déjà ouvert dans deux vues : une seule notification. Tester séparément la situation où aucune vue n’est active.
5. Avec plusieurs auteurs, identifier l’expéditeur grâce à son avatar et son nom. Ouvrir, replier et changer de salon aussi bien au clavier qu’à la souris. Essai sur macOS avant de promettre la parité Linux.

## À décider ensemble
- **Forme de la fenêtre principale et des onglets** : interface graphique légère, TUI enrichie ou combinaison. Faire une maquette fictive avant de figer la technologie.
- Comportement des alertes Rex quand les fenêtres sont fermées ; fallback macOS à décider.
- **Administration intégrée** : piste après le pilote (lecture seule et réservée aux administrateurs), sans action destructive en V1.
- Hors périmètre initial : multi-serveur, appels audio/vidéo, applis mobiles, administration destructive, exécution distante, moteur graphique dédié. GIFs et médias riches sont à évaluer après le socle ; l’envoi d’une capture est un test d’ergonomie.
- Aucun code, publication, changement du serveur ou branchement d’un compte de production avant validation de ce cahier des charges.
