---
name: pausa-deepseek
description: Pausa eller återstarta DeepSeek-agenten i felixarvid2/Lodestone. Används när användaren
  säger "pausa deepseek", "stoppa agenten", "starta agenten igen" eller liknande.
---

# Pausa DeepSeek-agenten

Agenten körs av arbetsflödet `.github/workflows/deepseek-agent.yml` på `main`. Det startar på
minut 11 och 41 varje timme, och en körning som gav en ändring startar dessutom själv nästa körning
(jobbet `next`). Varje körning börjar med jobbet `gate`, som stoppar körningen om agenten är pausad.

## Välj sätt

| Sätt | När | Vem kan göra det |
|---|---|---|
| A. Pausfil (standard) | Vanlig paus, syns i historiken | Claude eller du |
| B. Repovariabel | Snabb paus utan commit | Bara du, i GitHub |
| C. Stäng av arbetsflödet | Stopp på längre sikt | Bara du, i GitHub |

En Claude-session i molnet kan inte göra B eller C: proxyn släpper inte igenom GitHubs
Actions-inställningar. Försök inte ta dig runt det.

## A. Pausfil (det jag gör)

Pausen gäller när en tom `docs/agent/PAUSED` finns på `main`. Lodestone tar emot ändringar till
`main` bara genom en PR, så pausen börjar gälla när PR:en är mergad (CI tar runt 20 minuter).

1. Utgå från senaste `main` på sessionens arbetsgren:
   `git fetch lodestone main && git merge --ff-only FETCH_HEAD` (eller börja grenen från `FETCH_HEAD`).
2. Skapa filen och committa:
   ```bash
   : > docs/agent/PAUSED
   git add docs/agent/PAUSED
   git commit -m "Pause the DeepSeek agent"
   ```
3. Pusha grenen, öppna en PR mot `main` och merga den när CI är grönt (merge commit), som vanligt.
4. Kontrollera att filen finns på `main` (svar 200 betyder pausad):
   `gh api "repos/felixarvid2/Lodestone/contents/docs/agent/PAUSED?ref=main" --jq .path`
5. Kontrollera körningarna och berätta för användaren om någon fortfarande pågår:
   `gh api "repos/felixarvid2/Lodestone/actions/workflows/deepseek-agent.yml/runs?per_page=5" --jq '.workflow_runs[]|[.status,(.conclusion//"-"),.event,.created_at]|@tsv'`

## B. Repovariabel

Settings → Secrets and variables → Actions → Variables → `DEEPSEEK_AGENT_PAUSED` = `true`. Då hoppas
`gate` över och ingen körning gör något.

## C. Stäng av arbetsflödet

Actions → DeepSeek agent → "…" → Disable workflow. Då startar inga körningar alls.

## Starta igen

- A: `git rm docs/agent/PAUSED`, committa och merga till `main` genom en PR.
- B: ta bort variabeln eller sätt den till något annat än `true`.
- C: Actions → DeepSeek agent → Enable workflow.

Agenten kör bara när ingen av pauserna gäller: har både filen och variabeln satts måste båda tas
bort.

## Bra att veta

- **En körning som redan har kommit förbi `gate` kör klart** och kan fortfarande öppna och merga
  en PR. Den kan bara avbrytas under Actions, av användaren.
- **Köade körningar stoppar av sig själva.** `gate` läser pausfilen från senaste `main` genom
  API:t, inte från den commit körningen startade på. Svarar API:t med något annat fel än 404
  stoppas körningen också.
- **Agenten kan inte häva pausen själv.** `guard.sh` underkänner varje ändring som rör
  `docs/agent/PAUSED`.
- **Pausa bara när användaren ber om det**, och berätta efteråt om det fanns en körning som
  fortfarande pågick.
