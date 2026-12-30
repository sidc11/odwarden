import { _t } from "@web/core/l10n/translation";

export function loanTitle(loan) {
    return _t("Loan of %s", loan.book);
}
