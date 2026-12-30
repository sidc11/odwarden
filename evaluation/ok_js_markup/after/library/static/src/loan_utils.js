import { markup } from "@odoo/owl";
import { _t } from "@web/core/l10n/translation";

export function loanTitle(loan) {
    return _t("Loan of %s", loan.book);
}

/** The text for the notification service, which shows markup as HTML. */
export function loanMessage(loan) {
    return markup`<b>${loan.book}</b> <span>${loan.borrower}</span>`;
}
