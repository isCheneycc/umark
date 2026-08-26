.PHONY: app inspect-app sign-app verify-app dmg verify-dmg release-dry-run

app:
	./scripts/build-app.sh

inspect-app:
	./scripts/inspect-app.sh

sign-app:
	./scripts/sign-app.sh

verify-app:
	./scripts/verify-app.sh

dmg:
	./scripts/build-dmg.sh

verify-dmg:
	./scripts/verify-dmg.sh

release-dry-run:
	./scripts/release-dry-run.sh
