# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## État du dépôt

Le cahier des charges `CAHIER-DES-CHARGES.md` (v0.3) est **validé depuis le 2026-12-19** et reste la source de vérité ; le relire avant toute proposition. Pile retenue : Rust, matrix-rust-sdk, ratatui (+ ratatui-image). Pas encore de code : le jalon 1 est une maquette fictive dans Rex (moteur factice, deux salons fictifs, sans serveur ni compte).

**Règles** : aucun changement du serveur Matrix sans décision explicite. Le compte de production n'est branché qu'après validation de la connexion MAS, du chiffrement et de la vérification de l'appareil sur le compte de test (jalon 2), d'abord en lecture et sans `/admin`. Commits directement sur `main` tant que l'utilisateur est seul contributeur ; passer aux branches et pull requests si d'autres contributeurs arrivent.

Mettre à jour ce fichier (commandes de build, lint, tests, architecture) dès qu'une stack est retenue.

## Produit visé (résumé)

Client Matrix convivial, aussi fluide au clavier qu'à la souris, mono-serveur (Synapse + MAS) et mono-compte. **V1 : un seul utilisateur, dans Rex uniquement** (aucun autre terminal pris en charge). **V2 : vue Web qui reproduit ce qui se passe dans Rex** (autre vue du même moteur), puis éventuellement un client lourd qui l'enveloppe. Ce n'est pas un client terminal façon iamb. Fils intercalés qui restent à leur place, lu/non-lu par fil, onglets par salon et par fil, administration par commandes `/admin` (API Admin MAS pour les comptes, Synapse pour salons/médias/signalements, élévation à la demande). Voir le cahier des charges pour le détail.

## Contraintes d'architecture déjà posées

- **Moteur local** (modules : moteur, décision des alertes, affichage des alertes, routeur « ouvrir <adresse> », adaptateur Rex) : il détient l'unique session Matrix et fait une seule synchronisation ; chaque fenêtre Rex est un processus client, joint en V1 par une socket Unix 0600 (aucune écoute réseau ; API HTTP loopback seulement en V2 avec la vue Web). Le moteur ne connaît ni Rex ni le terminal, pour que la vue Web V2 soit un simple client de plus. En découlent la cohérence des brouillons et des non-lus entre les vues, une position de lecture propre à chaque vue et une seule notification par mention, même si le salon est ouvert dans deux vues.
- Tout ce qui est propre à Rex (onglets, état, reprise, notifications, `rex open` pour MAS et Element Call) passe par un seul module d'adaptation ; **aucune dépendance à Rex pour le protocole Matrix**.
- **Piège Rex** : sur ce poste, `/opt/homebrew/bin/rex` est (R)?ex, un outil de déploiement Perl, qui masque la CLI du terminal Rex dans le PATH. Appeler `"$REX_BIN_DIR/rex"` (variable définie dans les onglets Rex). Commandes utiles : `window new <nom>`, `window ls --json`, `focus <nom>`, `run`, `open <url>`, `block types`.
- Pas d'Electron.
- Réutiliser un SDK Matrix maintenu ; ne pas implémenter de chiffrement soi-même.
- Les fils sont des fils Matrix standard (interopérables avec Element), affichés en ligne sous le message parent, sans volet latéral, et sans voler la position de défilement.
- Authentification OAuth 2.0 via MAS dans le navigateur système, retour en loopback ; ne pas modifier le serveur.
- Sécurité : protéger les données locales, ne jamais journaliser de secrets ni de contenu de message, ne rien synchroniser vers un autre hôte par défaut, ne pas mettre le texte des messages dans l'aperçu des notifications.
- Cible : macOS d'abord, parité Linux seulement après essai.

## Hors périmètre initial

Multi-serveur, audio/vidéo intégrés au client (les salles vidéo s'ouvrent seulement dans le navigateur, via l'instance Element Call du serveur), vue Web et client lourd (V2), autres terminaux que Rex, applis mobiles, administration serveur destructive, exécution distante, moteur graphique dédié. En V1, l'administration se limite à la modération de salon et à la lecture côté serveur.
