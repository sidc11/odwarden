import { _t } from "@web/core/l10n/translation";

export function loanTitle(loan) {
    return _t("Loan of %s", loan.book);
}

export function showLoan(target, loan) {
    const line = document.createElement("div");
    line.className = "o_library_loan";
    line.innerHTML = `<b>${loan.book}</b> <span>${loan.borrower}</span>`;
    target.append(line);
}
