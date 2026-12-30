from markupsafe import Markup

from odoo import api, fields, models
from odoo.tools import format_date, html_escape


class LibraryLoan(models.Model):
    _name = 'library.loan'
    _description = "Loan"
    _inherit = ['mail.thread', 'portal.mixin']
    _order = 'date_due desc, id desc'

    book_id = fields.Many2one('library.book', required=True, index=True, ondelete='restrict')
    company_id = fields.Many2one(related='book_id.company_id', store=True, index=True)
    borrower_id = fields.Many2one('res.partner', required=True, index=True)
    date_due = fields.Date(required=True)
    date_returned = fields.Date()
    days = fields.Integer(default=14)
    fee = fields.Float()
    note = fields.Text()
    state = fields.Selection(
        [('open', "Open"), ('returned', "Returned"), ('late', "Late")],
        default='open', required=True, index=True,
    )

    def action_return(self):
        self.write({'state': 'returned', 'date_returned': fields.Date.context_today(self)})

    def _get_letter(self):
        """Return the text of the reminder letter for one loan, as HTML."""
        self.ensure_one()
        note = html_escape(self.note or '')
        template = self.env.ref('library.mail_template_letter', raise_if_not_found=False)
        if not template:
            return Markup()
        book = self.book_id
        borrower = self.borrower_id
        values = {
            'title': book.name,
            'author': book.author_id.name or '',
            'name': borrower.name,
            'street': borrower.street or '',
            'city': borrower.city or '',
            'zip': borrower.zip or '',
            'country': borrower.country_id.name or '',
            'date': format_date(self.env, self.date_due),
            'company': self.company_id.name,
        }
        parts = [
            Markup("<p>%(name)s<br/>%(street)s<br/>%(zip)s %(city)s<br/>%(country)s</p>") % values,
            Markup("<p>%(title)s, %(author)s: %(date)s</p>") % values,
        ]
        if self.state == 'late':
            parts.append(Markup("<p>%s</p>") % self.env._("The fee is %s.", self.fee))
        parts.append(Markup("<p>%(company)s</p>") % values)
        return Markup().join(parts)
